/* Audio through the converters of the chip: in on A0 (PA3), out on D13 (PA5). */
#pragma once
#include <stdint.h>

#define SAMPLE_RATE 48000
#define BLOCK 64

/* `timer_hz`: clock of TIM6. Returns 0, or the step that failed. */
int audio_start(uint32_t timer_hz);
/* Waits for a block of samples, 0..65535. NULL after a second without any. */
const uint16_t *audio_wait(void);
/* Where to write the block played next, 0..4095. */
uint16_t *audio_out(void);
/* Blocks that were not ready in time. */
extern volatile uint32_t audio_late;
extern volatile uint32_t audio_samples;
