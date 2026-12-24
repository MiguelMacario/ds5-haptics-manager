# Firmware do DS5Dongle

`keep-motors.patch` muda o firmware do
[DS5Dongle](https://github.com/loteran/DS5Dongle), na versão v0.7.2, para que um
comando do app não corte a vibração que o jogo pediu. É opcional: sem ele, o app
funciona, e a vibração volta no próximo comando do jogo.

O código alterado é MIT; veja [a licença do projeto](../../audio/LICENSE-DS5Dongle).
Como compilar, e o que acontece com os ajustes ao gravar, está na
[documentação](../../docs/DOCUMENTACAO.md#11-protocolos). Gravar um firmware
modificado é por sua conta e risco.
