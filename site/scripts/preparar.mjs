// Prepares what the site takes from the rest of the project: the pages of the
// code documentation, cut from docs/DOCUMENTACAO.md at each "## N. Título".
// They are made again on every build: edit the source, not them.
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { posix } from 'node:path';
import { fileURLToPath } from 'node:url';

const raiz = new URL('../../', import.meta.url);
const REPO = 'https://github.com/MiguelMacario/ds5-haptics-manager';

/** The address and the short name in the menu of each section, in order. */
export const codigo = [
  ['visao-geral', 'Visão geral'],
  ['pastas', 'Estrutura de pastas'],
  ['conceitos', 'Conceitos'],
  ['ds5', 'Falar com o controle'],
  ['ds5-service', 'Regras do app'],
  ['dsp', 'Análise de áudio'],
  ['ds5-app', 'A janela'],
  ['programas', 'Linha de comando'],
  ['esconder', 'Esconder o DualSense'],
  ['pipewire', 'Áudio e PipeWire'],
  ['protocolos', 'Protocolos'],
  ['arquivos', 'Arquivos e variáveis'],
  ['threads', 'Threads e locks'],
  ['instalador', 'Instalador'],
  ['compilar', 'Compilar e testar'],
  ['limitacoes', 'Limitações'],
  ['creditos', 'Créditos e licenças'],
].map(([pagina, menu]) => ({ pagina, menu }));

/** Runs `muda` on the lines that are not inside a code block. */
function foraDoCodigo(texto, muda) {
  let dentro = false;
  return texto.split('\n').map((linha) => {
    if (linha.trimStart().startsWith('```')) dentro = !dentro;
    else if (!dentro) return muda(linha);
    return linha;
  }).join('\n');
}

/** The anchor GitHub gives a heading. */
const ancora = (titulo) => titulo.toLowerCase().replace(/[^\p{L}\p{N}_\- ]/gu, '').trim().replaceAll(' ', '-');

function preparar() {
  const partes = readFileSync(new URL('docs/DOCUMENTACAO.md', raiz), 'utf8').split(/^## (?=\d+\. )/m).slice(1);
  if (partes.length !== codigo.length) throw new Error(`docs/DOCUMENTACAO.md tem ${partes.length} seções, e preparar.mjs conhece ${codigo.length}`);
  const titulos = partes.map((p) => p.slice(0, p.indexOf('\n')));
  const paginas = new Map(titulos.map((t, i) => [ancora(t), codigo[i].pagina]));

  const pasta = new URL('site/src/content/docs/codigo/', raiz);
  rmSync(pasta, { recursive: true, force: true });
  mkdirSync(pasta, { recursive: true });
  partes.forEach((parte, i) => {
    const titulo = titulos[i].replace(/^\d+\. /, '').replaceAll('`', '');
    const corpo = foraDoCodigo(parte.slice(titulos[i].length).replace(/\n---\s*$/, '\n'), (linha) => linha
      .replace(/^#(#{2,5} )/, '$1') // the section is the page now: its parts go up a level
      .replace(/\]\(#([^)]+)\)/g, (tudo, a) => (paginas.has(decodeURI(a)) ? `](../${paginas.get(decodeURI(a))}/)` : tudo))
      .replace(/\]\((?![a-z]+:|#|\.\.\/[a-z0-9-]+\/\))([^)]+)\)/g, (_, para) => `](${REPO}/blob/main/${posix.normalize(`docs/${para}`)})`));
    const cabeca = {
      title: titulo,
      description: `${titulo}: documentação do código do DS5 Haptics Manager.`,
      editUrl: `${REPO}/edit/main/docs/DOCUMENTACAO.md`,
      sidebar: { label: codigo[i].menu },
    };
    writeFileSync(new URL(`${codigo[i].pagina}.md`, pasta), `---\n${JSON.stringify(cabeca)}\n---\n${corpo}`);
  });

  // The credits are written once, in the README.
  const leiame = readFileSync(new URL('README.md', raiz), 'utf8');
  const creditos = leiame.split(/^## /m).find((parte) => parte.startsWith('Créditos\n'));
  if (!creditos) throw new Error('o README não tem a seção Créditos');
  const cabeca = { title: 'Créditos', description: 'Os projetos e as pessoas por trás do DS5 Haptics Manager.', editUrl: `${REPO}/edit/main/README.md`, tableOfContents: false };
  writeFileSync(new URL('site/src/content/docs/creditos.md', raiz), `---\n${JSON.stringify(cabeca)}\n---\n${creditos.replace(/^Créditos\n/, '').replace(/^###/gm, '##')}`);

  const publica = new URL('site/public/', raiz);
  mkdirSync(publica, { recursive: true });
  copyFileSync(new URL('docs/logo/kit/icone/icone.svg', raiz), new URL('icone.svg', publica));
  copyFileSync(new URL('docs/imagens/inicio.png', raiz), new URL('inicio.png', publica));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) preparar();
