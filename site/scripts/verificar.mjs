// Every link, picture and script of the site itself leads somewhere, and to a
// part of the page that exists.
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const saida = fileURLToPath(new URL('../../target/site/', import.meta.url));
const BASE = '/ds5-haptics-manager/';
const texto = (s) => s.replaceAll('&amp;', '&').replaceAll('&#38;', '&');

const paginas = new Map();
for (const nome of readdirSync(saida, { recursive: true })) {
  if (nome.endsWith('.html')) paginas.set(nome, readFileSync(join(saida, nome), 'utf8'));
}
const ids = new Map([...paginas].map(([nome, html]) => [nome, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => texto(m[1])))]));

const erros = [];
let links = 0;
for (const [nome, html] of paginas) {
  if (nome === '404.html') continue; // aberta em qualquer endereço
  const aqui = new URL(BASE + nome.replace(/index\.html$/, ''), 'http://site');
  for (const [, para] of html.matchAll(/\s(?:href|src)="([^"]*)"/g)) {
    const url = new URL(texto(para), aqui);
    if (url.origin !== 'http://site') continue;
    links += 1;
    const caminho = decodeURI(url.pathname);
    let arquivo = caminho.startsWith(BASE) ? caminho.slice(BASE.length) : null;
    if (arquivo === '' || arquivo?.endsWith('/')) arquivo += 'index.html';
    if (arquivo === null || !existsSync(join(saida, arquivo)) || !statSync(join(saida, arquivo)).isFile()) erros.push(`${nome}: ${para} não existe`);
    else if (url.hash && ids.has(arquivo) && !ids.get(arquivo).has(decodeURIComponent(url.hash.slice(1)))) erros.push(`${nome}: ${para} não tem esse trecho`);
  }
}
if (erros.length) {
  console.error(erros.join('\n'));
  process.exit(1);
}
console.log(`${paginas.size} páginas, ${links} links conferidos`);
