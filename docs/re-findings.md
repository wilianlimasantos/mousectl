# Achados de Engenharia Reversa e Análise de Protocolo HID (`mousectl`)

Este documento consolida a análise estática e de engenharia reversa dos instaladores, manuais e drivers proprietários em `mouses/` (extraídos fora do repositório em `/tmp/re-mouses/`, com `mouses/` ignorado no `.gitignore`), comparando-os com a base atual do `mousectl` para Attack Shark X11 (`src/driver/attack_shark_x11.rs`) e Logitech G203 (`src/driver/hidpp/`, `src/driver/logitech_g203.rs`).

## Convenções e Rigor de Evidência

- **`[D]` (Documentado / Decompilado / Observado estaticamente):** Fato extraído diretamente dos manuais PDF oficiais, arquivos XML de interface/recursos, hashes criptográficos SHA-256 ou decompilação estática no Ghidra (com nome do binário e endereço/função citados).
- **`[?]` (Inferido / Não verificado em hardware real):** Comportamento deduzido por compatibilidade com firmware OEM da família ou especificações HID++ 2.0 externas ao instalador online, ainda não validado com captura USB/HID em dispositivo físico conectado.

### Inventário de Artefatos Extraídos e Verificação de DLLs `[D]`

| Origem em `mouses/` | Extraído / Inspecionado em `/tmp/re-mouses/` | Binários principais | Observações / SHA-256 |
| --- | --- | --- | --- |
| `V6UserManual.pdf` | Renderizado via `pdftoppm` (`v6_en_*.png`) | — | Manual em EN/ZH (páginas 01–05) |
| `X6UserManual.pdf` | Renderizado via `pdftoppm` (`x6_en_*.png`) | — | Manual em EN/ZH (páginas 01–05) |
| `ATTACKSHARKV6.zip` | `/tmp/re-mouses/v6/unpacked/app/` (`innoextract`) | `AttackShark.exe`, `hiddriver_1..7,9..18.dll`, `hiddriver_4k_1.dll`, `hidapi.dll`, `res/MS/MS_1..MS_18` | Instalador unificado Attack Shark |
| `ATTACKSHARKX6.zip` | `/tmp/re-mouses/x6/unpacked/app/` (`innoextract`) | `X6.exe`, `hiddriver_1..2.dll`, `hidapi.dll`, `res/MS/MS_1` | Aplicativo dedicado do X6 |
| `M800mini & M800mini Pro.zip` | `/tmp/re-mouses/m800/unpacked/app/` (`innoextract`) | `DELUX.exe`, `hiddriver_1..6.dll`, `hiddriver_ms_7..19.dll`, `hidapi.dll`, `res/MS/MS_1..MS_19` | Instalador unificado Delux |
| `lghub_installer.exe` (71.3 MB) | `/tmp/re-mouses/lghub/` (`7z x`) | Stub PE nativo + `.rsrc/RCDATA/101` (`lghub_setup.exe`, `.text` ~70.4 MB) + 6 CABs WiX Burn | Downloader online (`GHubDownloader/1.0`) |

Todas as DLLs `hiddriver_1..18.dll` (V6), `hiddriver_1..2.dll` (X6) e `hiddriver_1..6.dll` / `hiddriver_ms_7..19.dll` (Delux) são **byte a byte idênticas** (`SHA-256: f9efbf0630218b3e13e894b132d77ceb16113acef1bc841e25af8ce57eac39f4`) `[D]`. Apenas `hiddriver_4k_1.dll` (empacotada no instalador do V6) é um binário distinto (`SHA-256: b28a38bb25a5672a9c774abc30ee000ba7a08f8b44ef98adcf96f9168ab97b34`) `[D]`.

---

## 1. Manuais (`V6UserManual.pdf` e `X6UserManual.pdf`) `[D]`

| Especificação | Attack Shark V6 (`V6UserManual.pdf`) | Attack Shark X6 (`X6UserManual.pdf`) |
| --- | --- | --- |
| **Modos de conexão** | USB Type-C, 2.4 GHz wireless, Bluetooth | USB Type-C, 2.4 GHz wireless, Bluetooth (3 canais: BT1 / BT2 / BT3) |
| **Nome Bluetooth** | `"ATTACK SHARK V6"` | `"X6 MOUSE"` |
| **Sensor óptico** | PixArt PAW3311 | PixArt PAW3395 (`original phase 3395`) |
| **Controlador / MCU** | Broadcom BK52820 | Não especificado no manual (`[?]`) |
| **Faixa de DPI e estágios padrão** | **800 (Vermelho) – 1600 padrão (Verde) – 2400 (Azul) – 3200 (Amarelo) – 8000 (Ciano) – 25000 (Roxo)** | **800 (Vermelho) / 1200 padrão (Verde) / 1600 (Azul) / 3200 (Amarelo) / 5600 (Azul-claro) / 26000 (Roxo)** |
| **Desligamento do LED de DPI** | Apaga após 5 segundos | Indicadores dedicados; detalhamento de apagamento contínuo não listado |
| **Polling Rate** | `125 / 250 / 500 / 1000 Hz` (ajustável via driver); Bluetooth `133 Hz` (não ajustável) | Wired `1000 Hz`, 2.4 GHz `1000 Hz`, Bluetooth `125 Hz` (via software `X6.exe`: `125/250/500/1000 Hz`) |
| **IPS / Aceleração / FPS** | `400 IPS` / `40G` | `650 IPS` / `50G` / `4000 FPS` |
| **Frequência RF / Alcance** | `2402 MHz – 2480 MHz` / `10 m` | `2402 MHz – 2480 MHz` |
| **Sleep leve** | Após `30 segundos` (ajustável via driver; acorda por movimento) | Após `10 segundos` (acorda por movimento) |
| **Deep sleep** | Após `10 minutos` (ajustável via driver; acorda por movimento ou clique) | Após `5 minutos` (acorda por movimento ou clique/teclas) |
| **Bateria e recarga** | `500 mAh`; carga `240 mA / 4.25 V – 5.25 V` | Carga `<= 300 mA / +3.7 V DC` (capacidade em mAh não impressa no painel EN `[D]`) |
| **LED de carga / bateria** | Carregando: rosa brilhante; bateria fraca: vermelho piscando; carga completa: verde brilhante | Carregando / bateria fraca: vermelho piscando; carga completa: verde aceso |
| **Base / Dock de carregamento** | Base com LED neon (apaga em 10 min; segurar botão da base por 3s liga/desliga luz da base) | Base magnética com porta USB para receptor e botão de luz (pressionar 5s liga/desliga) |
| **Switches / Encoder** | Omron `100 milhões` de ciclos; Encoder Fengshi Weiqi `300.000` ciclos | 7 botões ilustrados (L, R, Meio, Avançar, Voltar, DPI+, DPI-) |
| **Peso / Dimensões / Cabo** | `65 g ± 3 g`, `130 × 74,8 × 42,5 mm`, cabo Type-C `1,6 m` | `118,3 × 62,2 × 37,3 mm` (peso não impresso no painel EN) |
| **Pareamento sem fio** | Segurar botão 7 (fundo) 3s para pareamento 2.4G (LED vermelho) ou BT (LED azul) | Curto para alternar BT1/BT2/BT3; longo para parear BT |

### Divergências entre manuais e softwares `[D]`

1. **X6 (`X6UserManual.pdf` vs `X6.exe` + `ms_1_page.xml`):** O manual cita 6 estágios fixos (`800–26000 DPI`) e `1000 Hz`, além de sleep de `10s / 5 min`. No software `X6.exe` (`ms_1_page.xml` + `FUN_004143a0`/`FUN_00414060`), o firmware aceita até **8 estágios** de DPI configuráveis de `50 a 26000 DPI` (passo 50, `slider 1..520`), `125/250/500/1000 Hz` via USB/2.4G, sleep leve em múltiplos de `0.5 min` (`0x930 = 1` padrão = `30s`, `FUN_004101f0` usando `DAT_004218a0 = 0.5f`) e deep sleep em minutos (`0x92c = 1..60 min`, `FUN_00410070`).
2. **V6 (`V6UserManual.pdf` vs `AttackShark.exe` `CMS_17_Page`):** Os valores padrão inicializados em `FUN_004713e0` batem exatamente com o manual (`800, 1600, 2400, 3200, 8000, 25000 DPI`, `sleep = 0.5 min` [30s], `deep_sleep = 10 min`, `1000 Hz`). Além disso, `ms_page.xml` do `MS_17` oculta o painel principal de RGB (`ms_17_check_light visible="false"`) e Motion Sync (`ms_17_check_motion_sync visible="false"`), coerente com um mouse sem corpo RGB completo e com sensor PAW3311.

---

## 2. Engenharia Reversa — Attack Shark X6, Attack Shark V6 e Delux M800 Mini / Mini Pro

Todos os três fabricantes/modelos analisados pertencem à mesma família de firmware OEM (`VID 0x1D57` — Winchiphead/Compx/CX OEM `[D]`) já vista no Attack Shark X11 (`src/driver/attack_shark_x11.rs`), porém com **variações críticas** de sensor/curva de DPI, offsets de flags, escala de debounce, escala de bateria, modelo em eventos `0x03`, e um novo protocolo de transporte **4K/8K em Output Reports de 65 bytes** no dongle `1D57:FA65`.

### 2.1 Camada de Transporte HID e GATT `[D]`

| Interface / DLL / Transporte | Usado por | UsagePage / Usage | Operação Windows / HID | Função / Papel |
| --- | --- | --- | --- | --- |
| **`hiddriver_1.dll`** (`Open_FeatureDevice`) | X6, V6 (`MS_17`), Delux cabo/1K (`FUN_10001d70`) | `UsagePage = 0x000B` (`11`), `Usage = 0` | `HidD_SetFeature` / `HidD_GetFeature` | Envio de comandos (`0x04..0x0C`, `0xA0`) e leitura (quando suportada pelo firmware `[?]`) |
| **`hiddriver_1.dll`** (`Open_DevMonitor`) | X6, V6 (`MS_17`), Delux (`FUN_10001a70`) | `UsagePage = 0x000A` (`10`), `Usage = 0` | `ReadFile` em thread dedicada filtrando `buf[0] == 0x03` | Eventos OSD/assíncronos (`0x03 <model> <opcode> <lo> <hi>`) |
| **`hiddriver_4k_1.dll`** (`FUN_10002960`) | Empacotada em V6 (`AttackShark.exe` usa `0xFA65` p/ outros modelos `release 0x16/0x18`) | `0xFF00/1` (`OSD`), `0x000B/0` (`Feature`), `0xFF01/2` (`Report` USB `WriteFile`/`ReadFile`) | `WriteUSB` (`0x10003140`), `ReadUSB` (`0x10002f20`) | Canal estendido para dispositivos `4K` no driver Attack Shark |
| **`hidapi.dll` 4K/8K (`0x1D57:0xFA65`)** | Delux `MS_17`, `MS_18`, `MS_19` (`FUN_004165d0`, `FUN_0044f300`, `FUN_00474bd0`) | Escrita: `UsagePage = 0xFF00`, `Usage = 1`<br>Leitura OSD: `UsagePage = 0x000A`, `Usage = 0` | `hid_write(..., 0x41)` (Output Report **65 bytes**)<br>Thread OSD via `FUN_0040de00..` | Encapsula relatórios padrão em pacote externo `0x04` (ver 2.3) |
| **BLE GATT** | X6 (`FUN_00405880`/`406070`), V6 (`FUN_0040b4d0`), Delux (`FUN_0040b680`) | HID over GATT virtual (`0x045E:...`), Serviço `0xFEE3` (write) / `0xFEE4` (notify) | `BluetoothGATTSetCharacteristicValue` / `RegisterEvent` | Envia os mesmos payloads `04/05/08/09`, **bloqueando `0x06` polling** (`*param_1 != '\x06'`) |

### 2.2 Tabela Mestre de Identificadores (VID:PID, BT e ID de Modelo `0x03`) `[D]`

| Mouse / Página | USB Cabo (`VID:PID`) | Dongle 1K (`VID:PID`) | Dongle 4K/8K (`VID:PID`) | Bluetooth (`VID:PID`) | Byte `model` no evento `0x03` | Observações de Código / Binário |
| --- | --- | --- | --- | --- | --- | --- |
| **Attack Shark X11** (referência atual) | `1D57:FA55` | `1D57:FA60` | — | Não usado no driver Linux (`[D]`) | `0x55` (`'U'`) | Já implementado em `src/driver/attack_shark_x11.rs` |
| **Attack Shark X6 (`X6.exe` `MS_1`)** | `1D57:FA61` | `1D57:FA60` | — | `045E:0040` (`VID&02045E` / `PID&0040`) | `0x10` (aceita `0x1010/2010/...` em `FUN_004135f0`) | `X6.exe` `0x00407e00` / `0x0040e870` |
| **Attack Shark X6 (`AttackShark.exe` `CMS_3_Page`)** | `1D57:FA61` | `1D57:FA60` | — | `045E:0040` | `0x10` (`FUN_00413fe0` `iVar1 == 2`, `param_2[1] == 0x10`) | Nota: em `AttackShark.exe`, `CMS_1_Page` (`0xBE0`) aponta para `1D57:2055` / BT `045E:0085` / model `0x85` (outro modelo OEM); o X6 fica em `CMS_3_Page` (`0xCC518`, L15572-15606). |
| **Attack Shark V6 (`AttackShark.exe` `CMS_17_Page`)** | `1D57:2224` | `1D57:FA60` | Não ligado a `MS_17` (`FA65` filtra `release == 0x16`/`0x18`) | `045E:0224` | `0x24` (`'$'`) (`FUN_00413fe0` `iVar1 == 0x10`, `FUN_0046e400`) | `FUN_0046a2b0` |
| **Delux M800 Mini (`DELUX.exe` `CMS_17_Page`)** | `1D57:FA29` | `1D57:FA60` | `1D57:FA65` (`hid_write` `0x41` em `FUN_0044f300`) | `045E:0029` | `0x29` (`')'`) (`FUN_00414940` `iVar1 == 0x10`, `FUN_0046ad10`) | `FUN_004672a0`, `res/lan/EN.xml` (`device_17_text`) |
| **Delux M800 Mini 1 (`DELUX.exe` `CMS_18_Page`)** | `1D57:FA2A` | `1D57:FA60` | `1D57:FA65` (`hid_write` `0x41` em `FUN_00474bd0`) | `045E:002A` | `0x2A` (`'*'`) (`FUN_00414940` `iVar1 == 0x11`, `FUN_00474500`) | `FUN_0046fef0`, variante PAW3311 (`slider 1..220`), `res/lan/EN.xml` (`device_18_text`) |
| **Delux M800 Mini 2 (`DELUX.exe` `CMS_19_Page`)** | `1D57:FA2B` | `1D57:FA60` | `1D57:FA65` (`hid_write` `0x41` em `FUN_0044f300`) | `045E:002B` | `0x2B` (`'+'`) (`FUN_00414940` `iVar1 == 0x12`, `FUN_0047dcd0`) | `FUN_0047a2d0`, `res/lan/EN.xml` (`device_19_text`) |

> **Observação sobre "M800mini Pro" no arquivo `M800mini & M800mini Pro.zip` `[D]`/`[?]`:** O pacote contém um único executável (`DELUX Gaming Driver.exe`) com 19 páginas `MS_1..MS_19`. Em `res/lan/EN.xml`, aparecem tanto modelos antigos da linha M800 (`device_6_text = "M800Pro 3395"`, `device_7 = "M800Pro 3311"`, `device_8 = "M800PRO+"`, `device_9 = "M800Pro 3370"`, `device_14 = "M800 3395"`) quanto as três variantes específicas da linha Mini: `M800 Mini` (`MS_17`, `0xFA29`), `M800 Mini 1` (`MS_18`, `0xFA2A` — PAW3311, 1000 Hz em `FUN_004752d0`) e `M800 Mini 2` (`MS_19`, `0xFA2B` — PAW3395/8K, 8000 Hz em `FUN_0047e3a0`), todas compatíveis com o dongle `0xFA65`. A correspondência comercial exata entre os rótulos de caixa ("M800mini Pro") e `MS_17`/`MS_18`/`MS_19` depende do firmware/PID impresso no hardware vendido (`[?]`), embora todos os PIDs possíveis estejam cobertos pelas três classes.

### 2.3 Encapsulamento do Dongle 4K/8K `1D57:FA65` (`DELUX.exe`) `[D]`

Quando o mouse Delux está conectado via receptor `0x1D57:0xFA65` (`*(this + 0x42c) == 1` em `FUN_0044f300` / `FUN_00474bd0`), **nenhum pacote é enviado por `HidD_SetFeature`**. Em vez disso, o host envia **Output Reports HID de 65 bytes (`0x41`)** via `hid_write` para a interface `UsagePage = 0xFF00, Usage = 1`:

1. **Comandos padrão (`0x04`, `0x05`, `0x06`, `0x08`, `0x0C`):**
   - `out[0] = 0x04` (Report ID externo do canal 4K/8K)
   - `out[1] = (u8)(inner_len + 5)` (comprimento total do frame externo: 3 bytes de cabeçalho + `inner_len` + 2 bytes de checksum)
   - `out[2] = 0x00`
   - `out[3 .. 3 + inner_len] = inner_report[0 .. inner_len]` (o relatório interno completo com seu próprio Report ID e checksum interno nos últimos 2 bytes do payload)
   - `checksum = sum(out[0 .. 3 + inner_len]) as u16` (soma simples dos bytes em `u16`)
   - `out[3 + inner_len] = (checksum >> 8) as u8` (BE high)
   - `out[4 + inner_len] = (checksum & 0xFF) as u8` (BE low)
   - Restante preenchido com `0x00` até 65 bytes (`0x41`), seguido de `Sleep(500)`.

2. **Upload de macro (`0x09`) no `FA65`:**
   Em vez dos 3 pacotes `SetFeature` de 64 bytes usados no cabo / `FA60`, o `FA65` divide a macro (`128 B` de dados) em **2 Output Reports de 65 bytes**:
   - Frame 0: `out[0] = 0x04, out[1] = 0x40 (64), out[2] = 0x00`, `59` bytes (`0x3b`) de macro em `[3..62]`, checksum BE (soma `[0..62]`) em `[62..63]` (`uStack_92`/`uStack_91`), `Sleep(200)`.
   - Frame 1: `out[0] = 0x04, out[1] = 0x39 (57), out[2] = 0x01`, bytes restantes em `[3..55]`, checksum BE (soma `[0..55]`, `0x37` bytes) em `[55..56]` (`uStack_99`/`uStack_98`), `Sleep(200)`.

### 2.4 Mapa de Comandos e Offsets por Relatório `[D]`

#### A. Relatório `0x04` — DPI, Estágios, Cores de DPI e Flags de Sensor (56 bytes = `0x38`)

Estrutura base: `[0]=0x04`, `[1]=0x38`, `[2]=0x01`, `[5]=enabled_mask (bits 0..7)`, `[8..15]=stage[0..7].lo`, `[16..23]=stage[0..7].hi_or_mul`, `[24]=active_1based (1..8)`, `[25..48]=8 × RGB (3B cada)`, `[49]=model_flag`, `[50..51]=BE u16 sum(bytes[3..=49])`, `[52..55]=0`.

| Offset / Campo | Attack Shark X6 (`X6.exe` `FUN_004143a0`) | Attack Shark V6 (`AttackShark.exe` `FUN_0046ec90`) | Delux M800 Mini (`MS_17` `FUN_0044fdc0`) & Mini 2 (`MS_19` `FUN_0047e750`) | Delux M800 Mini 1 (`MS_18` `FUN_00475690`) |
| --- | --- | --- | --- | --- |
| **Byte `[3]`** | `angle_snap` (`0x944`, 0/1) | `angle_snap` (`0x948`, 0/1) | **`lod`** (`0x8b4`, 0/1) | `angle_snap` (`0x948`, 0/1) |
| **Byte `[4]`** | `ripple_control` (`0x940`, 0/1) | `ripple_control` (`0x944`, 0/1) | `ripple_control` (`0x944`, 0/1) | `ripple_control` (`0x944`, 0/1) |
| **Byte `[6]`** | `angle_snap` (`0x944`, espelhado `[D]`) | Bitmask faixa alta `221 <= slider <= 340` (`local_18[8..15]`) | **`angle_snap`** (`0x948`, 0/1) | Bitmask tabela PAW3311 (`slider < 221`) |
| **Byte `[7]`** | `motion_sync` (`0x948`, 0/1) | Bitmask faixa `slider >= 341` (`local_18[0..7]`) | **`motion_sync`** (`0x94c`, 0/1) | Bitmask alta (ver curva PAW3311) |
| **Bytes `[8..15]` e `[16..23]` (DPI)** | Linear: `v = slider - 1` (`slider 1..520` ⇒ `50..26000 DPI` passo 50). `[8+i] = v & 0xFF`, `[16+i] = v >> 8` | Não-linear (`PAW3311`, `slider 1..350`): `1..200` ⇒ `slider*50` (`50..10000`); `201..350` ⇒ `(slider-100)*100` (`10100..25000`). Usa LUTs `DAT_004e9694`, `DAT_004e9504`, `DAT_004e99b4` + `350 ⇒ 199` (ver detalhe abaixo) | Linear: `v = slider - 1` (`slider 1..520` ⇒ `50..26000 DPI` passo 50). `[8+i] = v & 0xFF`, `[16+i] = v >> 8` | Tabela PAW3311 `DAT_004e5a54` (`slider 1..220`, igual à `DAT_004e9694` inicial) |
| **Byte `[49]`** | `0x01` (`local_3b = 1`) | `0x02` (`local_4b = 2`) | **`0x03` (`MS_17`)** / **`0x02` (`MS_19`)** | `0x02` (`local_3b = 2`) |
| **Observação LOD** | `ms_1_option_lift_of_distance` (`0x8b4`) não é gravado em `0x04` em `FUN_004143a0` `[D]` | `ms_17_option_lift_of_distance` (`0x8b4`) não é gravado em `0x04` em `FUN_0046ec90` `[D]` | `0x8b4` vai direto no byte `[3]` `[D]` | `0x8b4` não vai no byte `[3]` `[D]` |

**Detalhamento da curva de DPI do Attack Shark V6 (`FUN_0046ec90` @ `0x0046ec90`, `AttackShark.exe`) `[D]`:**
- UI (`V6_range.c` L9135/L10251): se `slider <= 200`, `dpi = slider * 50`; se `slider > 200` (`201..350`), `dpi = (slider - 100) * 100`.
- Codificação em `0x04` para cada estágio `s = slider` (`1..350`):
  - `s < 201`: `[8+i] = DAT_004e9694[s]`, `[16+i] = 0`, bit `i` em `[6]`=0, bit `i` em `[7]`=0 (`DAT_004e9694[1..32] = [1,2,3,4,5,6,8,9,...,38]`, incremento ~1,18×/passo = `50 / 42,5` do registrador PAW3311 `[?]`).
  - `201 <= s <= 220`: `[8+i] = DAT_004e9694[s]`, `[16+i] = 1`, bit `i` em `[6]`=0, bit `i` em `[7]`=0.
  - `221 <= s <= 300`: `[8+i] = DAT_004e9504[s]`, `[16+i] = 0`, bit `i` em `[6]`=1, bit `i` em `[7]`=0.
  - `301 <= s <= 340`: `[8+i] = DAT_004e99b4[(s - 300) >> 1]`, `[16+i] = 1`, bit `i` em `[6]`=1, bit `i` em `[7]`=0.
  - `s == 350` (`25000 DPI` padrão do estágio 6): `[8+i] = 199 (0xC7)`, `[16+i] = 0`, bit `i` em `[6]`=0, bit `i` em `[7]`=1 (`341..349` usam `DAT_004e9698[((s - 100)*100)/150]`, `[16+i] = 0`, bit `[7]`=1).

#### B. Relatório `0x05` — LED, Sleep, Deep Sleep e Debounce (15 bytes = `0x0F`) `[D]`

| Offset | Campo | X6 (`FUN_00414060`) | V6 (`FUN_0046e8c0`) | Delux M800 Mini / 1 / 2 (`FUN_0046b820`/`752d0`/`7e3a0`) |
| --- | --- | --- | --- | --- |
| `[0..2]` | Cabeçalho | `05 0F 01` | `05 0F 01` | `05 0F 01` |
| `[3]` | Modo LED | `(mode & 0x0F) << 4` | `(mode & 0x0F) << 4` | `(mode & 0x0F) << 4` |
| `[4]` | Deep Sleep hi + Speed | `(deep_sleep & 0xF0) \| (9 - speed)` (`speed 1..8`) | `(deep_sleep & 0xF0) \| (9 - speed)` (`speed 1..8`) | `(deep_sleep & 0xF0) \| (9 - speed)` (`speed 1..8`) |
| `[5]` | Deep Sleep lo + Brilho | `(deep_sleep << 4) \| (bright se mode in {1, 9} senão 8)` | `(deep_sleep << 4) \| (bright se mode in {1, 5} senão 8)` | `(deep_sleep << 4) \| (bright se mode in {1, 9} senão 8)` |
| `[6..8]` | Cor RGB | `[R, G, B]` (`0x95c..0x95e`) | `[R, G, B]` (`0x960..0x962`) | `[R, G, B]` (`0x960..0x962`) |
| `[9]` | Sleep Leve (`0x930`) | `slider` (`1..60`, UI exibe `slider * 0.5 min` via `0.5f`) | `slider` (`1..60`, default `1` = `30s`) | `slider` (`1..60`, default `1`, UI `"Level 1 Sleep Timer: Min"`) |
| `[10]` | **Key Debounce** | **`ms / 2`** (`slider 2..25`, UI `val*2` = `4..50 ms`, `X6_all.c L9108`) | **`ms / 2`** (`slider 2..25`, UI `val*2` = `4..50 ms`, `V6_range.c L9259`) | **`ms` direto (`1 ms/passo`)** (`slider 1..50` ⇒ `1..50 ms`, `FUN_00456450`) |
| `[11..12]` | Checksum | `BE u16 sum(bytes[3..=10])` | `BE u16 sum(bytes[3..=10])` | `BE u16 sum(bytes[3..=10])` |

- **Enumeração de modos LED (`0..11`, XML `ms_lightmode1..12`) `[D]`:** `0` LED Off, `1` Static, `2` Breathing, `3` Neon, `4` Color Breathing, `5` Static DPI / Color Static, `6` Breathing DPI / Mixed Breathing, `7` Rainbow Wave, `8` Lightning, `9` Static Mixed Color, `10` Marquee, `11` Marquee 2.
- **Visibilidade de RGB na UI `[D]`:** Somente o X6 tem `ms_1_check_light visible="true"` (`ms_1_page.xml`). V6 (`MS_17`) e Delux M800 Mini / 1 / 2 (`MS_17..19`) definem `check_light visible="false"` no `*_page.xml` (embora enviem o pacote `0x05` normalmente para timers/debounce e default de LED). No Bluetooth (`combo_light_ble`), todos exibem apenas modos `0..5`.

#### C. Relatório `0x06` — Polling Rate (9 bytes = `0x09`) `[D]`

Formato: `[0]=0x06, [1]=0x09, [2]=0x01, [3]=code, [4]=!code, [5..8]=0`.

- **X6 (`FUN_00414060`), V6 (`FUN_0046e8c0`), Delux M800 Mini 1 (`MS_18` `FUN_004752d0`):**
  `code ∈ {8 (125 Hz), 4 (250 Hz), 2 (500 Hz), 1 (1000 Hz)}`. (No V6, os botões `ms_17_btn_prate_hs_1..7` estão no XML apenas como herança de template; `FUN_0046e8c0` só lê `0x938` e emite `8/4/2/1`).
- **Delux M800 Mini (`MS_17` `FUN_0046b820`) e M800 Mini 2 (`MS_19` `FUN_0047e3a0`):**
  Codificação **dual-nibble**:
  `code = ((hs_index + 1) << 4) | (usb_index + 1)`
  - Nibble baixo (`0x938 + 1`, USB): `1 = 125 Hz`, `2 = 250 Hz`, `3 = 500 Hz`, `4 = 1000 Hz`.
  - Nibble alto (`0x93c + 1`, HS 4K/8K): `1 = 125 Hz`, `2 = 250 Hz`, `3 = 500 Hz`, `4 = 1000 Hz`, `5 = 2000 Hz`, `6 = 4000 Hz`, `7 = 8000 Hz`.
  - Byte `[4] = !code` (complemento bit a bit de `[3]`).

#### D. Relatórios `0x08` (Botões), `0x09` (Macros), `0x0C`, `0xA0`/`0x0A`/`0x0B` e Eventos `0x03` `[D]`

1. **`0x0C` (Pre-commit / Reset de perfil):** `[0C 0A 01 FE 01 FE 00 00 00 00]` (10 bytes), enviado antes de gravar perfil completo ou resetar padrões em todos os binários analisados.
2. **`0x08` (Botões, 59 bytes = `0x3B`) e `0x09` (Macros):** Mesma arquitetura OEM do X11 (split 3×64 bytes `09 40 <slot> <part>` no USB/`FA60` e 2×65 bytes via `0x04` no `FA65` Delux).
3. **Leitura (`0xA0`, `0x0A`, `0x0B`):** Nos três binários analisados (`X6.exe`, `AttackShark.exe` `CMS_17_Page`, `DELUX.exe` `MS_17..19`), `GetFeature` é resolvido via `GetProcAddress`, porém o software oficial de PC **não emite leituras `GetFeature` (`0xA0`/`0x0A`/`0x0B`)** no fluxo normal — ele mantém estado local por perfil em disco e sincroniza mudanças do mouse por eventos `0x03`. Se o firmware de X6/V6/M800 responde a `0xA0`/`0x0A`/`0x0B` como o X11 depende de teste no hardware `[?]`.
4. **Eventos de Entrada `0x03` (`UsagePage 0x000A`):** Layout `[0]=0x03, [1]=model_id, [2]=opcode, [3]=p_lo, [4]=p_hi`:
   - `opcode 0x10`: estágio DPI ativo mudou (`param = 1..8`).
   - `opcode 0x20`: polling rate mudou (X6: código/índice; V6/Delux: `lo_nibble - 1` USB e `hi_nibble - 1` HS).
   - **`opcode 0x40` (X6, Delux M800 Mini/1/2) vs `opcode 0x41` (Attack Shark V6!)**: status de bateria (`state = buf[3]`, `level = buf[4]`):
     - **X6 (`0x4010`):** `level` válido em **`1..=10`** (`uVar2 < 0xb`, escala de 10%!), `state == 3` carregando.
     - **V6 (`0x4124`) e Delux M800 Mini / 1 / 2 (`0x4029/2A/2B`):** `level` válido em **`1..=100`** (`< 0x65`, porcentagem direta), `state == 2` carga completa (`100%`), `state == 3` carregando.
   - `opcode 0x50`: ACK de escrita sem fio (`buf[3] == 0` ⇒ aceito; `buf[4]` = report ID confirmado no X6 `FUN_004135f0`).
   - `opcode 0x60`: nível de bateria discreto (`1..=10`).
   - `opcode 0x70`: modo de LED alterado (`buf[3] >> 4`).
   - `opcode 0x80`: troca de perfil onboard (`1..=5`).

---

## 3. Logitech (`lghub_installer.exe` e Expansão HID++ 2.0)

### 3.1 Resultado da Análise de `lghub_installer.exe` `[D]`

A inspeção estática (7z, `strings` em PE/.NET e busca de padrões binários/hex) comprovou que **`lghub_installer.exe` (71.348.656 bytes) é exclusivamente um instalador/downloader online**, sem base local de dispositivos ou manifestos HID++:

- **Estrutura:** Stub PE nativo (`147.456 B`) que extrai `.rsrc/RCDATA/101` (`lghub_setup.exe`, binário .NET com seção `.text` de `70.450.146 B`) contendo 6 arquivos Microsoft `.cab` (redistribuíveis VC++ 2022 x86/x64/Arm64 + WiX Burn UX `wixstdba.dll`) e módulos `GHubDownloader/1.0` / `logi_installer_shared.dll`.
- **Endpoints encontrados:** `https://updates.ghub.logitechg.com`, `https://pipeline.logitech.io`, `https://2pipeline.s3.amazonaws.com` para baixar `manifest.json`, `update.json` e `installation.json` em tempo de instalação.
- **Busca por IDs Logitech:** **0 ocorrências** de `046d`, `c539`, `c53f`, `c092`, `c094`, `hidpp`, `OnboardProfiles`, `AdjustableDPI` ou `devices.json` (1 ocorrência isolada de `c547` e `c08b` corresponde a hashes/bytes aleatórios em dados binários assinados).

### 3.2 Generalização do Driver HID++ 2.0 para Famílias HERO e LIGHTSPEED

#### Estado atual no `mousectl` `[D]`

Os módulos existentes em `src/driver/hidpp/` e `src/driver/logitech_g203.rs` já oferecem uma base sólida de HID++ 2.0:
- **Transporte (`src/driver/hidpp/mod.rs`):** `LOGITECH_VID = 0x046d`, `HIDPP_USAGE_PAGE = 0xFF00`, pacotes Short (`0x10`, 7B) e Long (`0x11`, 20B), `DEVICE_INDEX_WIRED = 0xFF`, `find_feature` / `require_feature` (`IRoot 0x0000`), e `crc16_ccitt`.
- **Features (`src/driver/hidpp/features.rs`):** Já implementa `FEAT_IROOT (0x0000)`, `FEAT_DEVICE_NAME (0x0005)`, `FEAT_ADJUSTABLE_DPI (0x2201)`, `FEAT_REPORT_RATE (0x8060)`, `FEAT_REPORT_RATE_EXT (0x8061)`, `FEAT_COLOR_LED_EFFECTS (0x8070)`, `FEAT_RGB_EFFECTS (0x8071)`, `FEAT_RGB_ZONES (0x8081)` e `FEAT_ONBOARD_PROFILES (0x8100)`.
- **Perfis Onboard (`src/driver/hidpp/profile.rs`):** `OnboardProfileSector` já suporta os **Formatos `1..=8`** (`Protoss/Hyjal` até `Analog Buttons`), incluindo deslocamentos de `dpi_v1_component` (Formatos `1..=5`, tabela em `0x03`, botões em `0x20`, 16×4B) e **`dpi_v6_component` (Formatos `6..=8`, tabela em `0x04` com 5 slots × 5B contendo X/Y + LOD `u8`, taxa em `0x01`, botões em `0x30`, 12×4B)**, além de iluminação ativa/passiva (`0xD0..0xFB`) e CRC16-CCITT nos 2 bytes finais.

#### Limitações atuais que precisam ser generalizadas `[D]`

1. `logitech_g203.rs::detect()` aceita apenas `PID_G203_PRODIGY (0xC084)` e `PID_G203_LIGHTSYNC (0xC092)` com `DEVICE_INDEX_WIRED (0xFF)`.
2. `validate_dpi` trava a faixa em `200..=8000` em vez de consultar os limites reais reportados pelo sensor.
3. `apply_rgb_canonical` e `apply_live_lighting` pressupõem presença de LED RGB (ausente no G305, G Pro X Superlight e Superlight 2).
4. Não há suporte a `device_index = 1..=6` (receptores LIGHTSPEED) nem leitura de bateria (`0x1000`/`0x1004`).

#### Descoberta Dinâmica de Features e Suporte a Receptores `[?]` / `[D]`

Para generalizar para **G403 HERO, G502 HERO, G Pro HERO, G305, G703, G502 LIGHTSPEED, G Pro Wireless, G Pro X Superlight e Superlight 2**:

1. **Enumeração de Transporte (USB Direto vs Receptor LIGHTSPEED):**
   - **USB com fio (ou mouse LIGHTSPEED ligado no cabo USB):** interface `VID = 0x046D`, `UsagePage = 0xFF00` (ou `usage_page == 0 && interface_number == 1` no kernel HID legado), usando **`device_index = 0xFF`** (`[D]`).
   - **Receptores LIGHTSPEED (`0xC539`, `0xC53F`, `0xC547`, etc. `[?]`):** expõem a mesma coleção `0xFF00`, mas:
     - `device_index = 0xFF` endereça o próprio receptor dongle (consulta de slots/pareamento/eventos `0x41` de conexão wireless `[?]`).
     - **`device_index = 0x01..=0x06`** endereça os dispositivos pareados `[?]`.
     - No `detect()`, ao abrir um PID de receptor (`0xC539`/`0xC53F`/`0xC547`), sondar `device_index = 1..=6` com `IRoot::getFeature(0x0000)` (e/ou `0x0005` `getDeviceType`, considerando erro HID++ `0x08` / `ResourceError` / timeout curto como slot ausente/adormecido `[?]`). Como mouses LIGHTSPEED dedicados geralmente ocupam o índice `1`, testar `1..=6` com timeout curto (ex.: 150–250 ms) permite multi-dispositivo sem travar a enumeração.
     - Tratar respostas de dispositivo offline (`HID++ Error 0x07` Conexão / `0x08` Recurso `[?]`) com mensagem amigável ("mouse em sleep ou fora do alcance do receptor LIGHTSPEED").

2. **Descoberta Dinâmica de Capabilities (`FeatureCatalog`):**
   Em vez de um `CAPS` estático único para todos os modelos, executar na abertura `resolve_feature(id)` para construir as capacidades reais:
   - **`0x0003` (`DeviceInformation` `[?]`):** retorna quantidade de entidades (FW do mouse, receptor, bootloader), `unit_id` e protocolo; ajuda na identificação quando múltiplos modelos compartilham o mesmo receptor `0xC539`/`0xC547`.
   - **`0x0005` (`DeviceName` `[D]` em `features.rs`):** obtém `product_name` e `device_type` dinâmicos diretamente do firmware via HID++.
   - **`0x2201` (`AdjustableDPI` `[D]`) e `0x2202` (`ExtendedAdjustableDPI` `[?]`):**
     - Via `0x2201::getSensorDpiList` (`function 1`), ler faixas `min..max` e `step` reais (`200..12000` no G305/GPW inicial, `100..25600` no HERO 25K, `100..32000/44000` via `0x2202` no Superlight 2 `[?]`) em vez de hardcodar `200..8000`.
     - Via `0x2202` (HERO 2 / Superlight 2 `[?]`), suportar X/Y independentes e LOD por API direta caso presente.
   - **`0x8060` (`ReportRate` `[D]`) vs `0x8061` (`ExtendedReportRate` `[D]`/`[?]`):** já definidos em `features.rs`. Ler a bitmask `get_report_rate_list` para suportar dinamicamente `125..1000 Hz` (`0x8060`) ou até `2000/4000/8000 Hz` (`0x8061`, ex.: Superlight 2 via receptor/cabo `[?]`).
   - **`0x1000` (`BatteryLevelStatus` `[?]`) vs `0x1004` (`UnifiedBattery` `[?]`):**
     - Descobrir qual das duas features existe na tabela do mouse: `0x1004` é o padrão moderno (GPW, G502 LS, G703 HERO, Superlight, Superlight 2 `[?]`, retornando % exato + estado de carga + capacidade crítica), enquanto `0x1000` aparece em modelos mais antigos (ex.: G305 `[?]`). Somente dispositivos sem nenhuma das duas e sem bateria omitirão `battery`.
   - **`0x8070` / `0x8071` / `0x8081` (Iluminação RGB `[D]` em `features.rs`):** apenas expor `LightingEffect` se pelo menos uma dessas features for descoberta; caso contrário (`G305`, `Superlight`, `Superlight 2` `[?]`), configurar `DriverCaps { rgb_modes: &[], ... }`.
   - **`0x8100` (`OnboardProfiles` `[D]`):** ler `get_description()` -> `profile_format` (`1..=8`), `sector_size`, `profile_count` e `button_count`. O `OnboardProfileSector` (`src/driver/hidpp/profile.rs`) já interpreta e recalcula CRC16-CCITT para todos os Formatos `1..=8`, exigindo apenas parametrizar `dpi_range` (removendo a validação fixa de 8000 DPI) e opcionalmente expor LOD por estágio nos Formatos `6..=8` (`bytes[0x04 + i*5 + 4]` `[D]`).

#### Matriz Alvo de Generalização Logitech (`[D]` para G203, `[?]` para demais modelos até validação em hardware)

| Modelo | Conexão | Receptor típico | RGB | DPI / Polling esperados | Bateria HID++ | Formato `0x8100` esperado |
| --- | --- | --- | --- | --- | --- | --- |
| **G203 Prodigy / LIGHTSYNC (`[D]`)** | Cabo USB (`0xC084`/`0xC092`) | — | Sim (`0x8071`/`0x8081`) | `0x2201` (`200..8000`) / `0x8060` (`1000 Hz`) | — | Formato `4` (Harpy, 255B) (`[D]`) |
| **G403 HERO / G502 HERO / G Pro HERO (`[?]`)** | Cabo USB (`0xFF`) | — | Sim (`0x8071`/`0x8081`) | `0x2201` (`100..25600`) / `0x8060` (`1000 Hz`) | — | Formatos `4–6` (11–12+ botões no G502) |
| **G305 LIGHTSPEED (`[?]`)** | Receptor | `0xC53F` / `0xC539` | Não | `0x2201` (`200..12000`) / `0x8060` (`1000 Hz`) | `0x1000` (pilha AA) | Formatos `3–4` |
| **G703 / G502 LS / G Pro Wireless (`[?]`)** | Cabo + Receptor | `0xC539` | Sim (`0x8071`) | `0x2201` (`100..25600`) / `0x8060` (`1000 Hz`) | `0x1000` ou `0x1004` | Formatos `5–7` |
| **G Pro X Superlight (`[?]`)** | Cabo + Receptor | `0xC539` / `0xC547` | Não | `0x2201` (`100..25600`) / `0x8060` (`1000 Hz`) | `0x1004` | Formato `7` (`Bunny Hopping`) |
| **G Pro X Superlight 2 (`[?]`)** | Cabo + Receptor | `0xC547` | Não | `0x2202` (`100..32000+`) / `0x8061` (`2K/4K/8K Hz`) | `0x1004` | Formato `7–8` |

---

## 4. Comparação com `attack_shark_x11.rs` e Proposta de Arquitetura Rust

### 4.1 Comparação Técnica: X11 (`src/driver/attack_shark_x11.rs`) vs X6, V6 e Delux M800 Mini `[D]`

| Característica | Attack Shark X11 (`src/driver/attack_shark_x11.rs`) | Attack Shark X6 (`X6.exe` / `AttackShark.exe`) | Attack Shark V6 (`AttackShark.exe` `MS_17`) | Delux M800 Mini (`MS_17`) / Mini 1 (`MS_18`) / Mini 2 (`MS_19`) |
| --- | --- | --- | --- | --- |
| **VID:PID USB Cabo** | `1D57:FA55` | `1D57:FA61` | `1D57:2224` | `1D57:FA29` (`MS_17`), `FA2A` (`MS_18`), `FA2B` (`MS_19`) |
| **VID:PID Dongle** | `1D57:FA60` (1K) | `1D57:FA60` (1K) | `1D57:FA60` (1K) | `1D57:FA60` (1K) **e `1D57:FA65` (4K/8K)** |
| **Transporte Dongle** | `SetFeature`/`GetFeature` `0x000B/0` | `SetFeature` `0x000B/0` (sem leitura no app) | `SetFeature` `0x000B/0` (sem leitura no app) | `FA60`: `SetFeature`; **`FA65`: Output Report 65B (`hid_write` `0xFF00/1`)** |
| **Bluetooth (Windows)** | Documentado em `docs/ATTACKSHARK_X11_PROTOCOL.md` (`FEE3`/`FEE4`) | `045E:0040` (`FEE3`/`FEE4`) | `045E:0224` (`FEE3`/`FEE4`) | `045E:0029` / `002A` / `002B` (`FEE3`/`FEE4`) |
| **Sensor / DPI** | `PAW3311`, `50..22000` (`encode_dpi` linearizado com `SKIPPED_CODES`, `x2` `[16+slot]`, bitmask `high` `[6]/[7]` para `10001..22000` `[D]`) | `PAW3395`, `50..26000` (linear `dpi/50 - 1`, `slider 1..520`) | `PAW3311`, `50..25000` (**curva mista + 3 LUTs** `4e9694`/`4e9504`/`4e99b4` + `[6]/[7]`) | `MS_17`/`MS_19`: `50..26000` linear (`1..520`); `MS_18`: `PAW3311` (`1..220` via `DAT_004e5a54`) |
| **Relatório `0x04` `[3,4,6,7,49]`** | `[3]=angle_snap`, `[4]=ripple`, `[6]=[7]=high_bitmask`, `[49]=2` (`DpiReport::vendor_default` `[D]`) | `[3]=angle`, `[4]=ripple`, `[6]=angle`, `[7]=motion_sync`, `[49]=1` | `[3]=angle`, `[4]=ripple`, `[6]/[7]=bitmasks faixa alta DPI`, `[49]=2` | `MS_17`/`19`: `[3]=lod`, `[4]=ripple`, `[6]=angle`, `[7]=motion_sync`, `[49]=3/2`; `MS_18`: estilo V6 |
| **Relatório `0x05` LED** | `speed = 6 - v`, `bright` ativo em `{1, 5}` | `speed = 9 - v`, `bright` ativo em **`{1, 9}`**, RGB visível na UI | `speed = 9 - v`, `bright` ativo em `{1, 5}`, `check_light` oculto | `speed = 9 - v`, `bright` ativo em `{1, 9}`, `check_light` oculto |
| **Debounce (`0x05[10]`)** | Passo `2 ms` (`byte = ms / 2`) | Passo `2 ms` (`slider 2..25` ⇒ `4..50 ms`) | Passo `2 ms` (`slider 2..25` ⇒ `4..50 ms`) | **Passo `1 ms` (`slider 1..50` ⇒ `1..50 ms`)** |
| **Polling (`0x06[3]`)** | `8/4/2/1` (`125..1000 Hz`) | `8/4/2/1` (`125..1000 Hz`) | `8/4/2/1` (`125..1000 Hz`) | `MS_18`: `8/4/2/1`; **`MS_17`/`MS_19`: dual-nibble `((hs+1)<<4)\|(usb+1)` até `8000 Hz`** |
| **Bateria evento `0x03`** | `0x03 0x55 0x40 st pct (0..100)` | `0x03 0x10 0x40 st level (1..10 = x10%)` | `0x03 0x24 0x41 st pct (1..100)` | `0x03 0x29/2A/2B 0x40 st pct (1..100)` |
| **Leitura `0xA0`/`0x0A`/`0x0B`** | Implementada e verificada em readback (`[D]`) | Ausente no `X6.exe` (somente write + cache/perfil + eventos `0x03`) | Ausente no `AttackShark.exe` `MS_17` | Ausente no `DELUX.exe` `MS_17..19` |

### 4.2 Proposta de Estrutura de Módulos Rust (Sem Alterar Código Agora)

#### A. Família Attack Shark OEM `1D57` (`src/driver/oem_1d57/` ou `src/driver/attack_shark/`)

Extrair a lógica hoje acoplada dentro de `src/driver/attack_shark_x11.rs` para uma base compartilhada parametrizada por modelo:

```text
src/driver/
  mod.rs
  oem_1d57/
    mod.rs          # HidFeatureTransport (0x000B/0x000A), ACK/retry, snapshot 0x0A/cache fallback
    protocol.rs     # Serialização comum 0x04, 0x05, 0x06, 0x08, 0x09, 0x0C, checksum BE u16
    models.rs       # Specs estáticas: X11 (FA55/FA60), X6 (FA61/FA60), V6 (2224/FA60) + LUTs PAW3311 V6
  attack_shark.rs   # MouseDriver unificado para X11 / X6 / V6 (substitui ou envolve attack_shark_x11.rs)
  attack_shark_x11_buttons.rs  # Reaproveitado integralmente como codec de botões/macros 0x08/0x09
```

**Desambiguação crítica do dongle compartilhado `1D57:FA60` `[D]`/`[?]`:**
Como **X11, X6, V6 e Delux M800** usam exatamente o mesmo `VID:PID = 1D57:FA60` no dongle 1K, o `detect()` no `mousectl` não pode inferir o modelo só pelo `PID 0xFA60`. Recomenda-se uma cascata de detecção segura:
1. Ler `product_string()` / `bcdDevice` (`release_number`) do descritor USB quando distinto (`[?]`).
2. Se for `1D57:FA60` genérico, escutar brevemente (ou ao receber evento/ACK) o byte `buf[1]` (`model_id`) em relatórios `0x03` (`0x55` = X11, `0x10` = X6, `0x24` = V6, `0x29..0x2B` = Delux M800 `[D]`), ou sondar leitura `0x0B` (versão) / `0x0A` no X11.
3. Permitir override explícito via perfil/CLI (`--driver attack-shark-v6`, `--model x6`, etc.) para cenários onde o mouse está em sleep e não envia eventos `0x03` até ser movido `[?]`.

**Estado read-only de X6/V6 `[?]`:**
Caso testes em hardware mostrem que firmwares do X6 ou V6 **não respondem** a `0xA0`/`0x0A` (hipótese levantada porque `X6.exe` e `AttackShark.exe` não chamam `GetFeature`), o driver deve funcionar em modo híbrido com cache persistido em TOML/JSON por serial/caminho (semelhante ao que `attack_shark_x11.rs` já faz para macros/botões em `ButtonMap::cache_path()` `[D]`), usando o estado cacheado como base ao alterar um único campo sem sobrescrever os demais com zeros.

#### B. Módulo Separado para Delux M800 Mini / M800 Pro (`src/driver/delux_m800.rs`)

Embora o payload interno do Delux M800 comparta a mesma raiz OEM (`0x04..0x0C`), recomenda-se um **módulo próprio** (`src/driver/delux_m800.rs` reutilizando `oem_1d57::protocol` e `attack_shark_x11_buttons`), pelos seguintes motivos estruturais `[D]`:
1. **Transporte dedicado `1D57:FA65` (4K/8K):** precisa encapsular todos os comandos em Output Reports de **65 bytes (`hid_device.write(&buf)`)** em `UsagePage 0xFF00, Usage 1` com cabeçalho `[0x04, len+5, 0x00]` e segundo checksum BE, além do split específico de macros (`0x04 0x40` + `0x04 0x39`), enquanto cabo (`0xFA29/FA2A/FA2B`) e dongle 1K (`0xFA60`) usam `SetFeature`.
2. **Polling Rate Dual-Nibble até 8000 Hz:** `MS_17` e `MS_19` usam `((hs_idx + 1) << 4) | (usb_idx + 1)` no relatório `0x06`, completamente diferente de `8/4/2/1` do X11/X6/V6/M800 Mini 1 (`MS_18`).
3. **Semântica divergente de offsets e unidades:**
   - Byte `[3]` de `0x04` significa **`LOD`** em `MS_17`/`MS_19` (e `angle_snap` em X11/X6/V6/`MS_18`).
   - Debounce em `[10]` de `0x05` é **1 ms por unidade (`1..=50 ms`)** no Delux (vs `2 ms` no Attack Shark).
   - Ausência de RGB principal (`check_light visible="false"`), devendo reportar `DriverCaps { rgb_modes: &[], ... }` e ocultar controles RGB.

#### C. Expansão do Módulo Logitech HID++ 2.0 (`src/driver/hidpp/` + `src/driver/logitech_hidpp.rs`)

Estrutura proposta mantendo compatibilidade integral com `G203 Prodigy` e `G203 Lightsync`:

```text
src/driver/
  hidpp/
    mod.rs          # HidppTransport { device, device_index: u8, ... }, lista de PIDs receptores LIGHTSPEED, erros 0x07/0x08
    receiver.rs     # Sondagem de slots 1..=6 em receptores (0xC539, 0xC53F, 0xC547, ...) e eventos 0x41
    features.rs     # Adição de 0x0003 DeviceInfo, 0x2202 ExtDpi, 0x1000 BatteryStatus, 0x1004 UnifiedBattery
    profile.rs      # Reuso de OnboardProfileSector (Formatos 1..=8), remoção do limite fixo 8000 DPI, suporte LOD em Format 6..=8
  logitech_hidpp.rs # Renomeação/evolução de logitech_g203.rs com DriverCaps dinâmico via FeatureCatalog + metadados por modelo
```

Pontos-chave da migração:
- **Reuso de `src/driver/logitech_g203.rs`:** preservar os fluxos já testados (`load_writable_profile_for_sector`, `ensure_directory_entry`, `commit_profile`, `crc16_ccitt`), removendo o filtro estático de apenas `0xC084`/`0xC092` e substituindo `validate_dpi(200..8000)` pela faixa consultada em `0x2201`/`0x2202`.
- **Metadados de modelo híbridos (`[?]`):** usar `0x0005` (`DeviceName`) + `0x8100` (`button_count`, `profile_format`) para configurar capacidades dinamicamente, recorrendo a uma tabela leve por nome/PID apenas para nomes amigáveis de botões extras (ex.: G502 com 11+ botões físicos vs Superlight com 5).
