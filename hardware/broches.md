# Plan des broches de la pédale

Deux cartes :

- `shield/` : Nucleo-H723ZG. Son, MIDI, bypass, footswitches, alimentation.
- `facade/` : contrôles, branchés sur la carte écran Waveshare
  ESP32-P4-WIFI6-Touch-LCD-4.3. Écran, carte SD, Bluetooth.

# Shield (Nucleo-H723ZG)

Vérifié par script : aucune broche en double, aucune broche réservée, fonctions
présentes sur le STM32H723ZGT6. Pas encore essayé sur la carte.

Sources : UM2407 rév. 6, p. 43-44, tableau 22 (connecteurs) ; p. 30, tableau 13
(Ethernet) ; p. 23, tableaux 6 et 7 (alimentation).

Dans KiCad : symbole `MCU_Module:NUCLEO144-H743ZI` (même carte MB1364),
empreinte `Module:ST_Morpho_Connector_144_STLink`. Elle numérote CN11 de 1 à 72
et CN12 de 73 à 144 : c'est la colonne « N° KiCad ».

## Audio (I2S3)

| Signal | Broche | Connecteur | N° KiCad |
|---|---|---|---|
| MCLK | PC7 | CN12-19 | 91 |
| BCLK | PC10 | CN11-1 | 1 |
| LRCK | PA15 | CN11-17 | 17 |
| ADC → STM32 | PC11 | CN11-2 | 2 |
| STM32 → DAC | PC12 | CN11-3 | 3 |
| Mute du DAC | PG1 | CN11-58 | 58 |
| Relais de bypass | PG0 | CN11-59 | 59 |

## Footswitches

| Signal | Broche | Connecteur | N° KiCad |
|---|---|---|---|
| FS1 | PG2 | CN11-42 | 42 |
| FS2 | PG3 | CN11-44 | 44 |
| FS3 | PD2 | CN11-4 | 4 |

## MIDI (USART6)

| Signal | Broche | Connecteur | N° KiCad |
|---|---|---|---|
| OUT | PG14 | CN12-61 | 133 |
| IN | PG9 | CN11-63 | 63 |

## Lien avec la façade ESP32-P4 (USART2)

| Signal | Broche | Connecteur | N° KiCad |
|---|---|---|---|
| TX | PD5 | CN11-41 | 41 |
| RX | PD6 | CN11-43 | 43 |

## Flash des presets, réserve (SPI4)

| Signal | Broche | Connecteur | N° KiCad |
|---|---|---|---|
| SCK | PE12 | CN12-49 | 121 |
| MISO | PE13 | CN12-55 | 127 |
| MOSI | PE14 | CN12-51 | 123 |
| CS | PE15 | CN12-53 | 125 |

## Audio

- PCM1808 (ADC) et PCM5102A (DAC) partagent BCLK et LRCK. MCLK, à 12,288 MHz
  (256 × 48 kHz), va seulement au PCM1808.
- PCM1808 : MD0 = MD1 = bas (esclave), FMT = bas (I2S). VCC = 5 V, VDD = 3,3 V.
  Pleine échelle 3 Vpp, entrée 60 kΩ : il faut le préampli avant.
- PCM5102A : SCK à la masse (PLL interne), FMT bas (I2S), XSMT = Mute du DAC.
  Tirer XSMT vers la masse, pour rester muet pendant le démarrage.

## Alimentation

Ne pas alimenter la Nucleo par VIN avec le 9 V : entre 9 et 12 V, elle
n'accepte que 250 mA. Le shield fabrique du 5 V à partir du 9 V et l'envoie sur
5V_EXT (CN11-6, 500 mA max), avec le cavalier JP2 sur 5-6. Allumer le 9 V avant
de brancher l'USB.

## À ne pas utiliser

- Ethernet : PA1, PA2, PA7, PB13, PC1, PC4, PC5, PG11, PG13
- USB : PA8 à PA12, PD10, PG7 (gardé pour les presets)
- ST-Link : PD8, PD9 (console), PA13, PA14, PB3
- LED et bouton de la Nucleo : PB0, PE1, PB14, PC13
- Horloges : PC14, PC15, PH0, PH1

## Contrôles

Les footswitches sont lus à intervalle régulier (`polling-mode`) et ferment vers
la masse. Ils restent sur la H723 pour que le bypass marche sans la façade.

# Façade (ESP32-P4-WIFI6-Touch-LCD-4.3)

Connecteur 40 broches de la carte Waveshare. Source : schéma Waveshare du
connecteur J3. Pas encore essayé sur la carte.

| Signal | GPIO | Broche |
|---|---|---|
| E1 A, B | 3, 4 | 12, 14 |
| E2 A, B | 5, 28 | 11, 16 |
| E3 A, B | 29, 30 | 20, 22 |
| E4 A, B | 31, 32 | 24, 31 |
| E5 A, B | 46, 47 | 35, 37 |
| E6 A, B | 49, 50 | 32, 34 |
| Potard Sensitivity (ADC1) | 21 | 15 |
| Potard Volume (ADC1) | 22 | 17 |
| I2C SDA, SCL | 7, 8 | 4, 6 |
| Interruption du MCP23017 | 52 | 38 |
| UART vers la H723 | 48 | 39 |
| UART depuis la H723 | 51 | 36 |

MCP23017 (adresse 0x20) : clics E1 à E5 sur GPA0 à GPA4, Retour GPA5, Page GPA6,
Sauver GPB0, Split GPB1, clic E6 GPB2, LED 1 GPA7, LED 2 GPB7, LED 3 GPB6.

Libres : GPIO 2, 24, 25. À éviter : 34, 35, 37, 38 (démarrage, port série
USB). La carte SD est câblée sur la carte Waveshare (GPIO 39 à 45).

## Nappe 2x5 entre les deux cartes

| Broche | Signal |
|---|---|
| 1, 2, 3 | +5 V |
| 7 | H723 (PD5) vers P4 |
| 9 | P4 vers H723 (PD6) |
| 4, 5, 6, 8, 10 | masse |
