#!/usr/bin/env bash
# Instala o DS5 Haptics Manager (Rust) no seu usuário.
#   ./install.sh               compila e instala
#   ./install.sh --autostart   instala e liga o autostart (abre na bandeja)
#   ./install.sh --uninstall   remove o app, preservando configuração e perfis
#   ./install.sh --audio       áudio do DS5Dongle: sink fixo + loopback de haptics
#   ./install.sh --no-audio    remove essa integração de áudio
#   ./install.sh --uhid        regra udev do /dev/uhid para o modo PS4 (pede sudo)
#   ./install.sh --no-uhid     remove essa regra
#   ./install.sh --hide        permite esconder o DualSense dos outros
#                              programas no modo Xbox 360/PS4 (pede sudo)
#   ./install.sh --no-hide     remove essa parte e mostra o DualSense de novo
#
# Usa os mesmos arquivos de configuração do app Python
# (~/.config/ds5_haptics_*.json), então perfis e ajustes continuam valendo.
# Substitui o lançador do menu e o comando ds5-profile; a pasta do app
# Python (~/.local/share/ds5-haptics-manager) não é tocada, e rodar o
# ./install.sh dele de novo volta para a versão Python.
set -euo pipefail

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"
BIN_DIR="$HOME/.local/bin"
SHARE_DIR="$HOME/.local/share/ds5-haptics-manager-rs"
APPS_DIR="$HOME/.local/share/applications"
AUTOSTART_DIR="$HOME/.config/autostart"
ICON_THEME_DIR="$HOME/.local/share/icons/hicolor"
DESKTOP_NAME="ds5-haptics-manager.desktop"
BINARIES=(ds5-haptics-manager ds5ctl ds5-profile)

UDEV_RULE="/etc/udev/rules.d/71-ds5-haptics-uhid.rules"
MODULES_CONF="/etc/modules-load.d/ds5-haptics-uhid.conf"

HIDE_GROUP="ds5hide"
HIDE_HELPER="/usr/local/libexec/ds5-hide-helper"
HIDE_OPENER="/usr/local/libexec/ds5-open"
HIDE_POLICY="/usr/share/polkit-1/actions/org.ds5hapticsmanager.hide.policy"
HIDE_RULE="/run/udev/rules.d/72-ds5-hide.rules"

WP_DIR="$HOME/.config/wireplumber/wireplumber.conf.d"
UNIT_DIR="$HOME/.config/systemd/user"
DONGLE_LIB="$HOME/.local/lib/ds5dongle"
LOOPBACK="ds5-haptics-loopback.service"
WATCHDOG="ds5-haptics-watchdog"

# Como instalar as dependências nesta distro.
deps_hint() {
    if command -v pacman >/dev/null; then
        echo "sudo pacman -S --needed rust pkgconf libxkbcommon wayland dbus"
    elif command -v apt >/dev/null; then
        echo "sudo apt install cargo pkg-config libxkbcommon-dev libwayland-dev libdbus-1-dev"
    else
        echo "instale cargo, pkg-config, libxkbcommon, wayland e dbus"
    fi
}

if [ "${1:-}" = "--audio" ]; then
    # Tudo no $HOME, sem sudo. O app espera o sink `ds5_dongle_sink` e a
    # unidade `ds5-haptics-loopback.service`, que no DS5Dongle vêm do
    # pacote do sistema (/usr/lib/ds5dongle + regra udev).
    for cmd in pactl pw-link pw-loopback pw-cli lsusb wireplumber; do
        command -v "$cmd" >/dev/null || { echo "FALTA  $cmd"; exit 1; }
    done
    echo "Integração de áudio do DS5Dongle"
    mkdir -p "$WP_DIR" "$UNIT_DIR" "$DONGLE_LIB"
    install -m 644 "$PROJECT_DIR/audio/51-ds5dongle.conf" "$WP_DIR/"
    install -m 755 "$PROJECT_DIR/audio/ds5-haptics-ensure" \
        "$PROJECT_DIR/audio/ds5-haptics-sources" "$DONGLE_LIB/"
    install -m 644 "$PROJECT_DIR/audio/$LOOPBACK" \
        "$PROJECT_DIR/audio/$WATCHDOG.service" \
        "$PROJECT_DIR/audio/$WATCHDOG.timer" "$UNIT_DIR/"
    systemctl --user daemon-reload
    # As regras do WirePlumber só são lidas quando ele inicia.
    systemctl --user restart wireplumber.service
    systemctl --user enable --now "$WATCHDOG.timer"
    echo "Pronto. Com o dongle ligado, o loopback sobe em até 30 s."
    exit 0
fi

if [ "${1:-}" = "--no-audio" ]; then
    systemctl --user disable --now "$WATCHDOG.timer" 2>/dev/null || true
    systemctl --user stop "$LOOPBACK" 2>/dev/null || true
    rm -f "$WP_DIR/51-ds5dongle.conf" "$UNIT_DIR/$LOOPBACK" \
        "$UNIT_DIR/$WATCHDOG.service" "$UNIT_DIR/$WATCHDOG.timer" \
        "$DONGLE_LIB/ds5-haptics-ensure" "$DONGLE_LIB/ds5-haptics-sources"
    rmdir "$DONGLE_LIB" 2>/dev/null || true
    systemctl --user daemon-reload
    systemctl --user restart wireplumber.service
    echo "Integração de áudio removida."
    exit 0
fi

if [ "${1:-}" = "--uhid" ]; then
    # Separado e com sudo à vista: é a única parte que muda o sistema fora
    # do $HOME, e só o modo PS4 (DualShock 4 virtual) depende dela.
    echo "Regra udev para o /dev/uhid (modo PS4)"
    sudo install -m 644 "$PROJECT_DIR/udev/71-ds5-haptics-uhid.rules" "$UDEV_RULE"
    sudo install -m 644 "$PROJECT_DIR/udev/ds5-haptics-uhid.conf" "$MODULES_CONF"
    sudo modprobe uhid
    sudo udevadm control --reload
    sudo udevadm trigger --subsystem-match=misc --action=add
    sleep 1
    if [ -w /dev/uhid ]; then
        echo "Pronto: /dev/uhid gravável. O modo PS4 já pode ser usado."
    else
        echo "A regra foi instalada; um logout/login aplica a permissão do /dev/uhid."
    fi
    exit 0
fi

if [ "${1:-}" = "--no-uhid" ]; then
    sudo rm -f "$UDEV_RULE" "$MODULES_CONF"
    sudo udevadm control --reload
    echo "Regra do /dev/uhid removida."
    exit 0
fi

confirm() {
    local answer
    read -r -p "$1 [s/N] " answer || answer=""
    case "$answer" in [sS]|[sS][iI][mM]) ;; *) echo "Nada foi alterado."; exit 1 ;; esac
}

if [ "${1:-}" = "--hide" ]; then
    command -v pkexec >/dev/null || { echo "FALTA  pkexec (pacote polkit)"; exit 1; }
    CARGO="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
    if [ -x "$CARGO" ]; then
        "$CARGO" build --release --manifest-path "$PROJECT_DIR/Cargo.toml" -p ds5-hide
    fi
    for bin in ds5-hide-helper ds5-open; do
        [ -x "$PROJECT_DIR/target/release/$bin" ] || { echo "FALTA  $bin compilado — $(deps_hint)"; exit 1; }
    done
    cat <<EOF

Vai ser instalado no sistema, com sudo:
  grupo  $HIDE_GROUP, sem nenhum membro
  $HIDE_HELPER   esconde e mostra o DualSense (só ele)
  $HIDE_OPENER          abre o DualSense escondido para este app
  $HIDE_POLICY
      quem está na frente do PC liga e desliga sem digitar senha

Isso evita que o jogo veja dois controles. Não é uma barreira de segurança:
outro programa seu que conheça o ds5-open também consegue abrir o DualSense.
Nada fica escondido até você ligar em Controle, e reiniciar o PC desfaz.

EOF
    confirm "Instalar?"
    getent group "$HIDE_GROUP" >/dev/null || sudo groupadd --system "$HIDE_GROUP"
    sudo install -d -m 755 /usr/local/libexec
    sudo install -o root -g root -m 755 "$PROJECT_DIR/target/release/ds5-hide-helper" "$HIDE_HELPER"
    sudo install -o root -g "$HIDE_GROUP" -m 2755 "$PROJECT_DIR/target/release/ds5-open" "$HIDE_OPENER"
    sudo install -o root -g root -m 644 "$PROJECT_DIR/polkit/org.ds5hapticsmanager.hide.policy" "$HIDE_POLICY"
    echo "Pronto. Em Controle, ligue \"Esconder o DualSense dos outros programas\"."
    echo "Vale na hora, mesmo com a Steam aberta."
    exit 0
fi

if [ "${1:-}" = "--no-hide" ]; then
    confirm "Remover o ajudante, a permissão e o grupo $HIDE_GROUP (com sudo)?"
    # Primeiro mostrar: sem o ajudante, só reiniciando o PC.
    if [ -x "$HIDE_HELPER" ]; then
        sudo "$HIDE_HELPER" show || {
            echo "Não foi possível mostrar o DualSense; nada foi removido. Reinicie o PC e tente de novo."
            exit 1
        }
    fi
    sudo rm -f "$HIDE_RULE" "$HIDE_HELPER" "$HIDE_OPENER" "$HIDE_POLICY"
    if getent group "$HIDE_GROUP" >/dev/null; then
        sudo groupdel "$HIDE_GROUP"
    fi
    echo "Removido. O DualSense está visível para todos os programas."
    exit 0
fi

if [ "${1:-}" = "--uninstall" ]; then
    echo "Removendo o DS5 Haptics Manager (Rust)"
    for bin in "${BINARIES[@]}"; do
        rm -f "$BIN_DIR/$bin" && echo "  removido  $BIN_DIR/$bin"
    done
    rm -rf "$SHARE_DIR" && echo "  removido  $SHARE_DIR"
    for f in "$APPS_DIR/$DESKTOP_NAME" "$AUTOSTART_DIR/$DESKTOP_NAME"; do
        if grep -q "$BIN_DIR/ds5-haptics-manager" "$f" 2>/dev/null; then
            rm -f "$f" && echo "  removido  $f"
        fi
    done
    echo
    echo "Mantidos: ~/.config/ds5_haptics_settings.json, ds5_haptics_rules.json,"
    echo "ds5_haptics_manager.log e ds5_dongle_backups/."
    if [ -e "$HIDE_HELPER" ]; then
        echo "Continua no sistema a parte que esconde o DualSense: ./install.sh --no-hide"
    fi
    exit 0
fi

echo "== DS5 Haptics Manager (Rust) =="
command -v pw-link >/dev/null || echo "  aviso  pw-link ausente — as funções de áudio não vão funcionar"
CARGO="$(command -v cargo || echo "$HOME/.cargo/bin/cargo")"
if [ -x "$CARGO" ]; then
    for lib in xkbcommon wayland-client dbus-1; do
        if ! pkg-config --exists "$lib" 2>/dev/null; then
            echo "FALTA  $lib — $(deps_hint)"
            exit 1
        fi
    done
    echo "Compilando (release)…"
    "$CARGO" build --release --manifest-path "$PROJECT_DIR/Cargo.toml" \
        -p ds5-app -p ds5ctl -p ds5-profile
else
    # Sem Rust, os binários já compilados servem, se rodarem aqui e se o
    # código não tiver mudado depois deles.
    for bin in "${BINARIES[@]}"; do
        path="$PROJECT_DIR/target/release/$bin"
        if [ ! -x "$path" ] || ldd "$path" 2>&1 | grep -q "not found"; then
            echo "FALTA  cargo, e não há binário pronto de $bin — $(deps_hint)"
            exit 1
        fi
    done
    if [ -n "$(find "$PROJECT_DIR/crates" "$PROJECT_DIR/tools" "$PROJECT_DIR/audio" -type f \
            -newer "$PROJECT_DIR/target/release/ds5-haptics-manager" -print -quit)" ]; then
        echo "FALTA  cargo — o código mudou depois da última compilação: $(deps_hint)"
        exit 1
    fi
    echo "  aviso  sem cargo: usando os binários já compilados em target/release"
fi

echo "Instalando…"
mkdir -p "$BIN_DIR" "$SHARE_DIR" "$APPS_DIR" "$ICON_THEME_DIR"
for bin in "${BINARIES[@]}"; do
    install -m 755 "$PROJECT_DIR/target/release/$bin" "$BIN_DIR/$bin"
    echo "  instalado  $BIN_DIR/$bin"
done
rm -rf "$SHARE_DIR/assets"
cp -r "$PROJECT_DIR/assets" "$SHARE_DIR/assets"
echo "  instalado  $SHARE_DIR/assets"
# O ajudante fica no sistema e só muda com --hide.
if [ -f "$HIDE_HELPER" ] && [ -n "$(find "$PROJECT_DIR/tools/ds5-hide" "$PROJECT_DIR/crates/ds5/src/hide.rs" \
        "$PROJECT_DIR/udev/72-ds5-hide.rules" -type f -newer "$HIDE_HELPER" -print -quit)" ]; then
    echo "  aviso  a parte que esconde o DualSense mudou: rode também ./install.sh --hide"
fi
cp -r "$PROJECT_DIR/assets/icons/hicolor/." "$ICON_THEME_DIR/"
command -v gtk-update-icon-cache >/dev/null &&
    gtk-update-icon-cache -q -t -f "$ICON_THEME_DIR" 2>/dev/null || true
# O menu do KDE lê um cache próprio, e o Plasma guarda na memória os ícones
# que já desenhou: sem o aviso, um ícone trocado só aparece no próximo login.
# É o mesmo sinal que as Configurações do Sistema mandam ao trocar o tema.
refresh_menu() {
    command -v kbuildsycoca6 >/dev/null && kbuildsycoca6 >/dev/null 2>&1 || true
    if command -v dbus-send >/dev/null; then
        for group in 0 1 2 3 4 5; do
            dbus-send --session --type=signal /KIconLoader \
                org.kde.KIconLoader.iconChanged "int32:$group" 2>/dev/null || true
        done
    fi
}

# O nome do arquivo tem de ser igual ao app_id da janela
# (ds5-haptics-manager): é por ele que o Wayland liga a janela ao ícone.
write_desktop() {
    cat > "$1" <<EOF
[Desktop Entry]
Name=DS5 Haptics Manager
Comment=Gerenciador de haptics, gatilhos adaptativos e DS5Dongle
Exec=$BIN_DIR/ds5-haptics-manager $2
Icon=ds5-haptics-manager
Terminal=false
Type=Application
Categories=Game;Utility;
StartupNotify=true
StartupWMClass=ds5-haptics-manager
EOF
}
write_desktop "$APPS_DIR/$DESKTOP_NAME" ""
refresh_menu
echo "  instalado  $APPS_DIR/$DESKTOP_NAME"

if [ "${1:-}" = "--autostart" ]; then
    mkdir -p "$AUTOSTART_DIR"
    write_desktop "$AUTOSTART_DIR/$DESKTOP_NAME" "--hidden"
    echo "  autostart ligado (abre na bandeja)"
elif grep -q "frontend/bin/ds5-desktop\|main.py" "$AUTOSTART_DIR/$DESKTOP_NAME" 2>/dev/null; then
    # O autostart do app Python abriria os dois juntos.
    write_desktop "$AUTOSTART_DIR/$DESKTOP_NAME" "--hidden"
    echo "  autostart do app Python trocado pelo do Rust"
fi

echo
echo "Pronto. Abra pelo menu (DS5 Haptics Manager) ou rode: ds5-haptics-manager"
echo "O perfil de um jogo da Steam entra sozinho quando ele abre. Para aplicar antes disso, nas opções de lançamento dele:"
# Caminho completo: o Steam aberto pelo menu não herda o PATH do shell.
echo "  $BIN_DIR/ds5-profile \"Nome do perfil\" -- %command%"
if ! systemctl --user cat "$LOOPBACK" >/dev/null 2>&1; then
    echo "Para a vibração pelo som: no app, Áudio > Configurar automaticamente"
    echo "(ou ./install.sh --audio)."
fi
