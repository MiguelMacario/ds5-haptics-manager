// Tudo aqui é um extra: sem JavaScript, o site inteiro continua legível.
const cena = document.querySelector('.cena');
const sons = {};
function tocar(nome, ao = () => {}) {
  Object.values(sons).forEach((s) => { s.pause(); s.currentTime = 0; s.dispatchEvent(new Event('ended')); });
  const som = (sons[nome] ??= new Audio(`sons/${nome}.ogg`));
  som.onended = ao;
  som.play().catch(ao);
}
function chegar() {
  cena.classList.remove('chegou');
  void cena.offsetWidth; // recomeça a animação
  cena.classList.add('chegou');
}
if (cena) {
  setTimeout(chegar, 500);
  document.querySelector('#conectar').addEventListener('click', () => { chegar(); tocar('connected'); });
  document.querySelectorAll('.cores input').forEach((i) => i.addEventListener('change', () => {
    document.documentElement.style.setProperty('--luz', i.value);
    chegar();
  }));
}
document.querySelectorAll('.som').forEach((b) => b.addEventListener('click', () => {
  tocar(b.dataset.som, () => b.classList.remove('toca'));
  b.classList.add('toca');
}));
document.querySelectorAll('.comando button').forEach((b) => b.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(b.parentElement.querySelector('code').textContent.trim());
    b.textContent = 'Copiado';
  } catch { b.textContent = 'Selecione'; }
  setTimeout(() => { b.textContent = 'Copiar'; }, 1800);
}));
// O índice: aberto em telas largas, e marca onde se está.
const indice = document.querySelector('.indice details');
if (indice) {
  indice.open = matchMedia('(min-width: 861px)').matches;
  const links = new Map([...indice.querySelectorAll('a')].map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
  const partes = [...document.querySelectorAll('.artigo h2[id]')].filter((h) => links.has(h.id));
  const marcar = () => {
    const agora = partes.findLast((h) => h.getBoundingClientRect().top < 140) ?? partes[0];
    links.forEach((a, id) => a.classList.toggle('aqui', id === agora?.id));
  };
  addEventListener('scroll', marcar, { passive: true });
  marcar();
}
