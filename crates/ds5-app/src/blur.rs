//! Asks the desktop to blur what is behind the window.
//!
//! iced does not offer it, so this speaks to the compositor over the
//! window's own Wayland connection: `ext_background_effect_v1` (current
//! KWin and others), else KDE's older `org_kde_kwin_blur`. Where neither
//! exists (GNOME, X11) the answer is no and the window stays opaque.

use std::cell::RefCell;
use std::ffi::c_void;
use std::mem::ManuallyDrop;

use raw_window_handle::{RawWindowHandle, WindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalList, GlobalListContents};
use wayland_client::protocol::{wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry::WlRegistry, wl_surface::WlSurface};
use wayland_client::{delegate_noop, Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self as manager, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
};
use wayland_protocols_plasma::blur::client::{org_kde_kwin_blur::OrgKdeKwinBlur, org_kde_kwin_blur_manager::OrgKdeKwinBlurManager};

#[derive(Default)]
struct State {
    can_blur: bool,
}

enum Maker {
    Standard(ExtBackgroundEffectManagerV1),
    Kde(OrgKdeKwinBlurManager),
}

enum Effect {
    Standard(ExtBackgroundEffectSurfaceV1),
    Kde(OrgKdeKwinBlur),
}

struct Blur {
    queue: EventQueue<State>,
    compositor: WlCompositor,
    maker: Maker,
    connection: Connection,
    /// The window it is on now. Closing to the tray ends the window, and
    /// opening it again makes another one.
    current: Option<(ObjectId, Effect)>,
}

thread_local! {
    /// Windows live on the main thread, and so does this. Never torn down:
    /// at exit winit closes the connection first, and giving these objects
    /// back to it after that crashed.
    static BLUR: RefCell<Option<ManuallyDrop<Blur>>> = const { RefCell::new(None) };
}

/// Turns the blur behind a window on or off. Returns whether it is on; it
/// shows with the window's next frame. For `iced::window::run_with_handle`.
pub fn set(window: WindowHandle<'_>, on: bool) -> bool {
    try_set(window, on).unwrap_or(false)
}

fn try_set(window: WindowHandle<'_>, on: bool) -> Option<bool> {
    let RawWindowHandle::Wayland(surface) = window.as_raw() else { return None };
    BLUR.with_borrow_mut(|slot| {
        if slot.is_none() {
            *slot = Some(ManuallyDrop::new(Blur::connect(display_of(surface.surface.as_ptr())?)?));
        }
        let blur = slot.as_mut()?;
        // SAFETY: winit keeps the surface alive while its handle is borrowed.
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), surface.surface.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&blur.connection, id).ok()?;
        blur.apply(&surface, on)
    })
}

/// The connection a surface belongs to. iced hands over the window only, so
/// libwayland is asked (1.23 and later; before that, no blur).
fn display_of(surface: *mut c_void) -> Option<*mut c_void> {
    // SAFETY: the library is already loaded by winit, this only finds it
    // again, and the signature is the one in wayland-client-core.h.
    unsafe {
        let library = libc::dlopen(c"libwayland-client.so.0".as_ptr(), libc::RTLD_NOW);
        if library.is_null() {
            return None;
        }
        let symbol = libc::dlsym(library, c"wl_proxy_get_display".as_ptr());
        if symbol.is_null() {
            return None;
        }
        let get_display: unsafe extern "C" fn(*mut c_void) -> *mut c_void = std::mem::transmute(symbol);
        Some(get_display(surface)).filter(|d| !d.is_null())
    }
}

impl Blur {
    fn connect(display: *mut c_void) -> Option<Blur> {
        // SAFETY: winit's connection, open for as long as the app runs. This
        // side has a queue of its own and never closes it.
        let connection = Connection::from_backend(unsafe { Backend::from_foreign_display(display.cast()) });
        let (globals, mut queue): (GlobalList, EventQueue<State>) = registry_queue_init(&connection).ok()?;
        let handle = queue.handle();
        let compositor = globals.bind(&handle, 1..=4, ()).ok()?;
        let mut state = State::default();
        let standard = globals.bind::<ExtBackgroundEffectManagerV1, _, _>(&handle, 1..=1, ()).ok();
        // The manager says right away whether blur is among its effects.
        queue.roundtrip(&mut state).ok()?;
        let maker = match standard.filter(|_| state.can_blur) {
            Some(manager) => Maker::Standard(manager),
            None => Maker::Kde(globals.bind(&handle, 1..=1, ()).ok()?),
        };
        Some(Blur { queue, compositor, maker, connection, current: None })
    }

    fn apply(&mut self, surface: &WlSurface, on: bool) -> Option<bool> {
        let handle = self.queue.handle();
        // One effect per surface is all the protocol allows: reuse it.
        let same = self.current.take().filter(|(id, _)| *id == surface.id() && surface.is_alive());
        let effect = match same {
            Some((_, effect)) => effect,
            None => match &self.maker {
                Maker::Standard(m) => Effect::Standard(m.get_background_effect(surface, &handle, ())),
                Maker::Kde(m) => Effect::Kde(m.create(surface, &handle, ())),
            },
        };
        match &effect {
            Effect::Standard(e) if on => {
                // Larger than any window: the compositor clips it.
                let region = self.compositor.create_region(&handle, ());
                region.add(0, 0, i32::MAX, i32::MAX);
                e.set_blur_region(Some(&region));
                region.destroy();
            }
            Effect::Standard(e) => e.set_blur_region(None),
            Effect::Kde(e) if on => {
                e.set_region(None); // the whole window
                e.commit();
            }
            Effect::Kde(e) => {
                if let Maker::Kde(m) = &self.maker {
                    m.unset(surface);
                }
                e.release();
                self.connection.flush().ok()?;
                return Some(false);
            }
        }
        self.current = Some((surface.id(), effect));
        self.connection.flush().ok()?;
        Some(on)
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for State {
    fn event(state: &mut State, _: &ExtBackgroundEffectManagerV1, event: manager::Event, _: &(), _: &Connection, _: &QueueHandle<State>) {
        if let manager::Event::Capabilities { flags: WEnum::Value(flags) } = event {
            state.can_blur = flags.contains(manager::Capability::Blur);
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut State, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<State>) {}
}

delegate_noop!(State: ignore WlCompositor);
delegate_noop!(State: ignore WlRegion);
delegate_noop!(State: ignore ExtBackgroundEffectSurfaceV1);
delegate_noop!(State: ignore OrgKdeKwinBlurManager);
delegate_noop!(State: ignore OrgKdeKwinBlur);
