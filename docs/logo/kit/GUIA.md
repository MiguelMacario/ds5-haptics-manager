# DS5 Haptics Manager: guia do logo

## A ideia
**Som vira toque.** Barras de som crescem até se fecharem num D sólido: o som
do jogo vira algo que você sente. O D é o do nome.

## Versões
| Uso | Arquivo |
|---|---|
| Principal | `assinatura/horizontal-cor` |
| Espaço quadrado ou estreito | `assinatura/empilhado-cor` |
| Fundo escuro | `-reverso` (lilás e branco) ou `-branco` |
| Uma cor só | `-preto` ou `-branco` |
| Só o símbolo | `simbolo/` |
| Ícone do app e bandeja | `icone/` |

Cada arquivo existe em SVG (o original) e, fora da pasta `icone/`, em PNG.

## Espaço livre
Deixe em volta pelo menos a largura da barra do meio do símbolo (1/8 da altura).

## Tamanho mínimo
- Símbolo: 16 px. Até 48 px, use os arquivos `icone-16` a `icone-48`: foram
  desenhados pixel a pixel. Não reduza o grande.
- Assinatura horizontal: 120 px de largura.

## Cores
| Nome | HEX | RGB | CMYK aproximado |
|---|---|---|---|
| Violeta | #5A2FE0 | 90, 47, 224 | 60, 79, 0, 12 |
| Noite | #1B1030 | 27, 16, 48 | 44, 67, 0, 81 |
| Lilás | #B9A3FF | 185, 163, 255 | 27, 36, 0, 0 |

Branco sobre violeta tem contraste 7,2:1; lilás sobre noite, 8,4:1. O CMYK é
uma conta direta: peça uma prova antes de imprimir.

## Letras
Open Sans ExtraBold e SemiBold, já convertidas em contorno. A licença da fonte
(aberta) permite esse uso.

## Evite
Esticar, girar, inverter o símbolo, trocar as cores, pôr brilho, sombra ou
contorno, mudar a distância entre as barras, e usar lilás sobre fundo claro.

## Refazer os arquivos
`python3 tools/logo.py` redesenha tudo, inclusive os ícones do app. O logo
anterior não faz parte do repositório.
