# Firmware for the Nucleo-H723ZG

- `rust/`: `bass-engine` as a C library
- `bench/`: cycles per audio block, for every preset
- `live/`: plays through the converters of the chip, to try things out before
  there is a codec

```sh
west build -b nucleo_h723zg -d build-live live -p
west flash -d build-live
```

Add `-- -DSELFTEST=1` to test `live` without any wiring. It talks at 115200
baud on the USB port of the ST-Link.

A0 (PA3) only takes 0 to 3.3 V: never plug a bass or an audio output straight
into it. The signal goes through 10 µF, then 1 kΩ, with 10 kΩ to 3V3 and 10 kΩ to
GND between the two. The output is D13 (PA5), through 10 µF.
