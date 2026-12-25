---
title: Problemas comuns
description: O que fazer quando algo não funciona.
tableOfContents: false
---

| O que acontece | O que fazer |
|---|---|
| Aparece "Controle bloqueado" | Instale `steam-devices` ou `game-devices-udev` e reconecte |
| A versão nova não aparece | O app antigo segue na bandeja; use **Sair** e abra de novo |
| O jogo vê dois controles | Ligue o esconderijo, explicado em [Modo do controle](../modo/). Se o jogo já estava aberto, reabra-o. |
| Não vibra com o som | Em **Áudio**, veja a configuração do PipeWire. No Bluetooth do PC, ligue a chave na mesma página. |
| DualShock 4 indisponível | Rode `./install.sh --uhid` |
| A cor da luz muda sozinha | Desligue "Barra de luz mostra a bateria" na página **Dongle** |
| A ponte DSX não liga | Outro programa está usando a porta 6969 |

Não resolveu? A página **Eventos** mostra o que o app fez. Copie as últimas linhas e [abra um aviso no GitHub](https://github.com/MiguelMacario/ds5-haptics-manager/issues).
