import baixa from '../../../assets/sounds/battery-low.ogg?url';
import carregado from '../../../assets/sounds/charged.ogg?url';
import conectado from '../../../assets/sounds/connected.ogg?url';
import desconectado from '../../../assets/sounds/disconnected.ogg?url';
import './abas.js';

// Tudo aqui é um extra: sem JavaScript, o site inteiro continua legível.
const um = (seletor, em = document) => em.querySelector(seletor);
const todos = (seletor, em = document) => [...em.querySelectorAll(seletor)];
const parado = matchMedia('(prefers-reduced-motion: reduce)');

// ---- os sons e o controle da abertura
const arquivos = { connected: conectado, disconnected: desconectado, 'battery-low': baixa, charged: carregado };
const sons = {};
function tocar(nome, ao = () => {}) {
  Object.values(sons).forEach((s) => { s.pause(); s.currentTime = 0; s.onended?.(); });
  const som = (sons[nome] ??= new Audio(arquivos[nome]));
  som.onended = ao;
  som.play().catch(ao);
}
const cena = um('.cena');
function chegar() {
  cena.classList.remove('chegou');
  void cena.offsetWidth; // recomeça a animação
  cena.classList.add('chegou');
}
if (cena) {
  setTimeout(chegar, 500);
  um('#conectar').addEventListener('click', () => { chegar(); tocar('connected'); });
  todos('.cores input').forEach((i) => i.addEventListener('change', () => {
    document.documentElement.style.setProperty('--luz', i.value);
    chegar();
  }));
}
todos('.som').forEach((b) => b.addEventListener('click', () => {
  tocar(b.dataset.som, () => b.classList.remove('toca'));
  b.classList.add('toca');
}));

// ---- a prova dos gatilhos
const prova = um('[data-prova]');
if (prova) {
  const barras = um('.barras', prova);
  const curso = um('input[type=range]', prova);
  const leitura = um('.medida', prova);
  barras.innerHTML = '<i></i>'.repeat(10);
  let preset, volta;
  const mostrar = () => {
    const valor = Number(curso.value);
    const ponto = Math.min(9, Math.floor(valor / 10));
    const forca = preset.forca[ponto];
    [...barras.children].forEach((b, i) => {
      b.style.setProperty('--f', preset.forca[i]);
      b.className = valor > 0 && i <= ponto ? (i === ponto ? 'ja aqui' : 'ja') : '';
    });
    barras.classList.toggle('pulsa', preset.batidas > 0 && forca > 0);
    const jaResistiu = preset.forca.slice(0, ponto).some((f) => f > 0);
    const texto = valor === 0 ? 'Solto'
      : forca === 0 ? (jaResistiu ? 'Cedeu' : 'Livre')
      : preset.batidas ? `Pulsa ${preset.batidas} vezes por segundo`
      : `Resistência ${forca.toLocaleString('pt-BR')} de 8`;
    if (leitura.textContent !== texto) leitura.textContent = texto;
  };
  // Aperta sozinho uma vez: onde o gatilho resiste, anda mais devagar.
  const apertar = () => {
    cancelAnimationFrame(volta);
    if (parado.matches) { curso.value = 100 * (preset.forca.findIndex((f) => f > 0) + 1) / 10 - 5; return mostrar(); }
    let antes, x = 0;
    const passo = (agora) => {
      x += Math.min(agora - (antes ?? agora), 40) * 0.13 / (1 + 0.42 * preset.forca[Math.min(9, Math.floor(x / 10))]);
      antes = agora;
      curso.value = Math.min(100, x);
      mostrar();
      if (x < 100) volta = requestAnimationFrame(passo);
    };
    volta = requestAnimationFrame(passo);
  };
  const escolher = (i, anima) => {
    preset = JSON.parse(i.dataset.preset);
    um('.sobre', prova).textContent = preset.sobre;
    curso.value = 0;
    mostrar();
    if (anima) apertar();
  };
  curso.addEventListener('input', () => { cancelAnimationFrame(volta); mostrar(); });
  todos('.presets input', prova).forEach((i) => i.addEventListener('change', () => escolher(i, true)));
  escolher(um('.presets input:checked', prova));
  // A primeira vez, quando aparece na tela.
  new IntersectionObserver((vistos, olho) => {
    if (vistos.some((v) => v.isIntersecting)) { olho.disconnect(); apertar(); }
  }, { threshold: 0.6 }).observe(barras);
}
