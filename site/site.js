// Tudo aqui é um extra: sem JavaScript, o site inteiro continua legível.
const um = (seletor, em = document) => em.querySelector(seletor);
const todos = (seletor, em = document) => [...em.querySelectorAll(seletor)];
const parado = matchMedia('(prefers-reduced-motion: reduce)');

// ---- os sons e o controle da abertura
const sons = {};
function tocar(nome, ao = () => {}) {
  Object.values(sons).forEach((s) => { s.pause(); s.currentTime = 0; s.onended?.(); });
  const som = (sons[nome] ??= new Audio(`sons/${nome}.ogg`));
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

// ---- abas: as setas andam entre elas, como o padrão pede
todos('[data-abas]').forEach((abas) => {
  const lista = um('.lista', abas);
  const botoes = todos('[role=tab]', lista);
  const marcar = () => {
    const b = botoes.find((x) => x.getAttribute('aria-selected') === 'true');
    lista.style.setProperty('--x', `${b.offsetLeft}px`);
    lista.style.setProperty('--w', `${b.offsetWidth}px`);
  };
  const abrir = (b, foco) => {
    botoes.forEach((x) => {
      const esta = x === b;
      x.setAttribute('aria-selected', esta);
      x.tabIndex = esta ? 0 : -1;
      document.getElementById(x.getAttribute('aria-controls')).hidden = !esta;
    });
    marcar();
    if (foco) { b.focus(); b.scrollIntoView({ block: 'nearest', inline: 'nearest' }); }
  };
  botoes.forEach((b, n) => {
    b.addEventListener('click', () => abrir(b));
    b.addEventListener('keydown', (e) => {
      const passo = { ArrowRight: n + 1, ArrowLeft: n - 1, Home: 0, End: botoes.length - 1 }[e.key];
      if (passo === undefined) return;
      e.preventDefault();
      abrir(botoes[(passo + botoes.length) % botoes.length], true);
    });
  });
  abas.classList.add('pronta');
  abrir(botoes[0]);
  requestAnimationFrame(() => abas.classList.add('solta')); // a marca só desliza depois de posta
  new ResizeObserver(marcar).observe(lista);
});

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

// ---- copiar
todos('.comando button').forEach((b) => b.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(um('code', b.parentElement).textContent.trim());
    b.textContent = 'Copiado';
  } catch {
    getSelection().selectAllChildren(um('code', b.parentElement));
    b.textContent = 'Ctrl+C';
  }
  setTimeout(() => { b.textContent = 'Copiar'; }, 1800);
}));
todos('.comando button').forEach((b) => b.setAttribute('aria-live', 'polite'));

// ---- imagens ampliadas; sem isto, o link abre a imagem
const lente = um('.lente');
todos('.ampliar').forEach((a) => a.addEventListener('click', (e) => {
  if (e.ctrlKey || e.metaKey || e.shiftKey) return;
  e.preventDefault();
  const [de, para] = [um('img', a), um('img', lente)];
  para.src = a.href;
  para.alt = de.alt;
  lente.showModal();
}));

// ---- busca
const busca = um('.busca');
const abre = um('.abre-busca');
const plano = (t) => t.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase();
let partes;
async function abrirBusca() {
  busca.showModal();
  um('input', busca).select();
  if (partes) return;
  partes = (await (await fetch('busca.json')).json()).map((p) => ({ ...p, pt: plano(p.t), px: plano(p.x) }));
  procurar();
}
function trecho(p, termo) {
  const span = document.createElement('span');
  const onde = p.px.indexOf(termo);
  // Sem os acentos, o texto pode ter outro tamanho: só então não há destaque.
  const igual = p.px.length === p.x.length;
  const de = Math.max(0, onde - 50);
  const [antes, meio, depois] = onde < 0 || !igual ? [p.x.slice(0, 130), '', ''] : [p.x.slice(de, onde), p.x.slice(onde, onde + termo.length), p.x.slice(onde + termo.length, onde + 90)];
  const marca = document.createElement('mark');
  marca.textContent = meio;
  span.append(de > 0 && meio ? '…' : '', antes, ...(meio ? [marca] : []), depois, '…');
  return span;
}
function procurar() {
  const termo = plano(um('input', busca).value.trim());
  const estado = um('#estado-busca');
  const lista = um('#achados');
  lista.replaceChildren();
  if (termo.length < 2) { estado.textContent = 'Por exemplo: gatilho, Proton, bandeja, PipeWire.'; return; }
  const palavras = termo.split(/\s+/);
  const achados = partes
    .filter((p) => palavras.every((w) => p.pt.includes(w) || p.px.includes(w)))
    .map((p) => ({ p, nota: (p.pt.startsWith(termo) ? 4 : p.pt.includes(termo) ? 3 : 0) + (p.px.includes(termo) ? 1 : 0) + (p.u.startsWith('guia') ? 1 : 0) }))
    .sort((a, b) => b.nota - a.nota).slice(0, 12);
  estado.textContent = achados.length ? `${achados.length} ${achados.length === 1 ? 'resultado' : 'resultados'}` : 'Nada encontrado. Tente uma palavra só, ou veja os problemas comuns no guia.';
  lista.append(...achados.map(({ p }) => {
    const li = document.createElement('li');
    const a = Object.assign(document.createElement('a'), { href: p.u });
    const t = Object.assign(document.createElement('strong'), { textContent: p.t });
    const o = Object.assign(document.createElement('small'), { textContent: p.o });
    a.append(t, o, trecho(p, p.px.includes(termo) ? termo : palavras.find((w) => p.px.includes(w)) ?? termo));
    a.addEventListener('click', () => busca.close());
    li.append(a);
    return li;
  }));
}
abre.hidden = false;
abre.addEventListener('click', abrirBusca);
um('input', busca).addEventListener('input', () => partes && procurar());
busca.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') { e.preventDefault(); busca.close(); return; } // sem isto, o primeiro só limpa o campo
  const links = todos('#achados a');
  const n = links.indexOf(document.activeElement);
  if (e.key === 'Enter' && n < 0) { e.preventDefault(); links[0]?.click(); }
  if (e.key === 'ArrowDown') { e.preventDefault(); links[Math.min(n + 1, links.length - 1)]?.focus(); }
  if (e.key === 'ArrowUp') { e.preventDefault(); (n > 0 ? links[n - 1] : um('input', busca)).focus(); }
});
addEventListener('keydown', (e) => {
  const escrevendo = /INPUT|TEXTAREA/.test(document.activeElement?.tagName) && document.activeElement.type !== 'range' && document.activeElement.type !== 'radio';
  if (busca.open || lente.open || escrevendo) return;
  if ((e.key === '/' && !e.ctrlKey) || (e.key === 'k' && (e.ctrlKey || e.metaKey))) { e.preventDefault(); abrirBusca(); }
});
// Clicar fora fecha.
[busca, lente].forEach((d) => d.addEventListener('click', (e) => { if (e.target === d) d.close(); }));

// ---- o índice: aberto em telas largas, e marca onde se está
const indice = um('.indice details');
if (indice) {
  const larga = matchMedia('(min-width: 861px)');
  indice.open = larga.matches;
  larga.addEventListener('change', () => { indice.open = larga.matches; });
  const links = new Map(todos('a', indice).map((a) => [decodeURIComponent(a.hash.slice(1)), a]));
  const titulos = todos('.artigo h2[id]').filter((h) => links.has(h.id));
  const marcar = () => {
    const agora = titulos.findLast((h) => h.getBoundingClientRect().top < 160);
    links.forEach((a, id) => a.classList.toggle('aqui', id === agora?.id));
    um('summary span', indice).textContent = agora ? `: ${links.get(agora.id).textContent}` : '';
    if (larga.matches) links.get(agora?.id)?.scrollIntoView({ block: 'nearest' });
  };
  indice.addEventListener('click', (e) => { if (e.target.closest('a') && !larga.matches) indice.open = false; });
  addEventListener('scroll', marcar, { passive: true });
  marcar();
}
