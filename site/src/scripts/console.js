// Sem JavaScript, as partes aparecem uma embaixo da outra.
const tela = document.querySelector('.console');
const fila = tela.querySelector('.fila');
const blocos = [...fila.querySelectorAll('[role=tab]')];
const partes = blocos.map((b) => document.getElementById(b.getAttribute('aria-controls')));
let agora = 0;

const pintar = (cor) => tela.style.setProperty('--a', cor);
const escolhida = () => tela.querySelector('.cores input:checked').value;

function abrir(n, foco) {
  if (tela.classList.contains('solta')) tela.classList.add('andou'); // a primeira parte já abre parada
  agora = (n + blocos.length) % blocos.length;
  blocos.forEach((b, i) => {
    b.setAttribute('aria-selected', i === agora);
    b.tabIndex = i === agora ? 0 : -1;
    partes[i].hidden = i !== agora;
  });
  pintar(partes[agora].querySelector('.cores') ? escolhida() : blocos[agora].dataset.cor);
  if (foco) blocos[agora].focus({ preventScroll: true });
  // Em telas estreitas, a fila anda para o bloco escolhido ficar à vista.
  const b = blocos[agora];
  fila.scrollTo({ left: b.offsetLeft - (fila.clientWidth - b.offsetWidth) / 2, behavior: 'smooth' });
}

tela.classList.add('pronta');
tela.querySelector('.dica').hidden = false;
abrir(0);
requestAnimationFrame(() => tela.classList.add('solta')); // nada se mexe antes do primeiro toque
blocos.forEach((b, i) => b.addEventListener('click', () => abrir(i)));
tela.querySelectorAll('.cores input').forEach((i) => i.addEventListener('change', () => pintar(i.value)));

const topo = () => document.documentElement.classList.toggle('desceu', scrollY > 40);
addEventListener('scroll', topo, { passive: true });
topo();

// As setas valem com a tela à vista, a não ser que outra peça precise delas.
addEventListener('keydown', (e) => {
  const em = document.activeElement;
  if (e.ctrlKey || e.altKey || e.metaKey || e.shiftKey || document.querySelector('dialog[open]')) return;
  if (em !== document.body && !fila.contains(em) && !em.closest('.console a, .console .ampliar')) return;
  if (scrollY > tela.offsetHeight / 2) return;
  const para = { ArrowRight: agora + 1, ArrowLeft: agora - 1, ...(fila.contains(em) && { Home: 0, End: blocos.length - 1 }) }[e.key];
  if (para === undefined) return;
  e.preventDefault();
  abrir(para, true);
});
