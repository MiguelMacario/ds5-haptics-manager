---
title: Atualizar e remover
description: Como passar para a versão nova ou tirar o app do PC.
tableOfContents: false
---

Para atualizar, na pasta do projeto:

```bash
git pull && ./install.sh
```

Depois, saia do app pela bandeja e abra de novo.

Para remover o app e manter os seus ajustes e perfis:

```bash
./install.sh --uninstall
```

O que foi instalado com a senha de administrador sai com `./install.sh --no-hide` e `./install.sh --no-uhid`.
