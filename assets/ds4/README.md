# report_descriptor.bin

O HID report descriptor de um DualShock 4 v1 (CUH-ZCT1x), 483 bytes.

Extraído de [ds4linux](https://github.com/PalashDalsaniya/ds4linux) (MIT,
© 2026 Palash Dalsaniya), arquivo `daemon/src/virtual_device.cpp`, array
`kDS4HidReportDescriptor`. Veja `LICENSE-ds4linux`.

Por que este arquivo existe em vez de um descriptor escrito à mão: um
descriptor mínimo com campos *vendor-defined* basta para o
`hid_playstation` casar (ele casa por VID:PID e decodifica por
deslocamento fixo), mas não declara *usages*. Com o descriptor real, se o
driver específico recusar o probe, o `hid-generic` ainda publica um
joystick usável -- eixos X/Y/Z/Rz, hat e 14 botões nomeados. É uma rede
de segurança que um descriptor inventado não dá.

Uma diferença deliberada em relação ao dump da Sony: o byte 76 é `0x3F`
e não `0x7F`. É o Logical Maximum de um campo de 6 bits, então 63 é o
valor correto; `0x7F` é um bug do firmware da Sony que o
[senseshock](https://github.com/palashdalsaniya/senseshock) preserva por
fidelidade e que o Windows recusa.

Conferido com o parser de `tools/spike_ds4_uhid.py --descriptor`:

| tipo | id | dados | com id |
| --- | --- | --- | --- |
| input | 0x01 | 63 | 64 |
| output | 0x05 | 31 | 32 |
| feature | 0x02 | 36 | 37 |
| feature | 0x12 | 15 | 16 |
| feature | 0xa3 | 48 | 49 |
