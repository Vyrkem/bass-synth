/* Plays the synth live: bass on A0, synth and dry on D13.
 *
 * A0 only takes 0 to 3.3 V: the bass must come through the bias circuit.
 * The blue button goes to the next preset.
 */
#include <math.h>
#include <stdlib.h>
#include <zephyr/drivers/gpio.h>
#include <zephyr/kernel.h>
#include <zephyr/sys/printk.h>
#include <zephyr/timing/timing.h>
#include <stm32_ll_rcc.h>

#include "audio.h"
#include "bass.h"

#define DRY 0.5f
#define SYNTH 0.6f
/* Raw distance from the middle: beyond, the signal is about to leave 0..3.3 V. */
#define TOO_LOUD 29500

static const struct gpio_dt_spec button = GPIO_DT_SPEC_GET(DT_ALIAS(sw0), gpios);

/* Written by the audio, read by the display. */
static volatile uint32_t peak, middle, worst_cycles;
static volatile int note = -1;
static volatile size_t preset = 3; /* Funk */

FUNC_NORETURN void bass_panic(void)
{
	printk("PANIC in Rust (out of memory?)\n");
	k_panic();
	CODE_UNREACHABLE;
}

static void display(void *a, void *b, void *c)
{
	static const char *const names[] = {"C",  "C#", "D",  "D#", "E",  "F",
					    "F#", "G",  "G#", "A",  "A#", "B"};
	uint32_t budget = timing_freq_get() / SAMPLE_RATE * BLOCK;
	uint32_t before = audio_samples;
	int64_t since = k_uptime_ticks();

	while (1) {
		k_msleep(500);
		uint32_t samples = audio_samples;
		int64_t now = k_uptime_ticks();
		uint32_t rate = (uint64_t)(samples - before) * CONFIG_SYS_CLOCK_TICKS_PER_SEC /
				(now - since);
		uint32_t level = peak, cycles = worst_cycles;
		int played = note;
		char title[24];

		peak = 0;
		worst_cycles = 0;
		bass_name(preset, title, sizeof(title));
		printk("%-12s level %3u%%  middle %4u mV  ", title, level * 100 / 32768,
		       middle * 3300 / 65536);
		if (played >= 0) {
			int nearest = (played + 50) / 100;

			printk("%-2s%d %+3d ct  ", names[nearest % 12], nearest / 12 - 1,
			       played - 100 * nearest);
		} else {
			printk("--          ");
		}
		printk("cpu %2u%%  late %u  %u Hz%s\n", (uint32_t)(100ULL * cycles / budget),
		       audio_late, rate,
		       level > TOO_LOUD ? "  *** TOO LOUD, TURN DOWN ***" : "");
		before = samples;
		since = now;
	}
}
K_THREAD_STACK_DEFINE(display_stack, 2048);
static struct k_thread display_thread;

static void play(void)
{
	static float in[BLOCK], out[2 * BLOCK];
	struct bass *synth = bass_new(preset, SAMPLE_RATE);
	float level = SYNTH * bass_level(preset);
	float rest = 32768.0f; /* the bias, followed slowly */
	bool was_pressed = false;

	while (1) {
		const uint16_t *raw = audio_wait();

		if (!raw) {
			printk("no samples from the ADC\n");
			continue;
		}
		timing_t start = timing_counter_get();
		uint32_t loudest = 0;

		for (int i = 0; i < BLOCK; i++) {
			loudest = MAX(loudest, (uint32_t)abs((int)raw[i] - 32768));
			rest += (raw[i] - rest) * 0.0005f; /* 4 Hz */
			in[i] = (raw[i] - rest) / 32768.0f;
		}
		peak = MAX(peak, loudest);
		middle = (uint32_t)rest;
		bass_process(synth, in, out, BLOCK);

		uint16_t *dac = audio_out();

		for (int i = 0; i < BLOCK; i++) {
#ifdef SELFTEST
			static uint32_t t;
			float cycles = 41.2f * (t++ % (SAMPLE_RATE * 5)) / SAMPLE_RATE;

			dac[i] = 2048 + 600 * sinf(6.2831853f * (cycles - floorf(cycles)));
#else
			float mix = DRY * in[i] + level * 0.5f * (out[2 * i] + out[2 * i + 1]);

			dac[i] = 2048 + (int)(1900.0f * CLAMP(mix, -1.0f, 1.0f));
#endif
		}
		note = bass_note(synth);
		timing_t end = timing_counter_get();

		worst_cycles = MAX(worst_cycles, (uint32_t)timing_cycles_get(&start, &end));

		bool pressed = gpio_pin_get_dt(&button) > 0;

		if (pressed && !was_pressed) {
			bass_free(synth);
			preset = (preset + 1) % (bass_count() - 1);
			synth = bass_new(preset, SAMPLE_RATE);
			level = SYNTH * bass_level(preset);
		}
		was_pressed = pressed;
	}
}

int main(void)
{
	LL_RCC_ClocksTypeDef clocks;

	timing_init();
	timing_start();
	gpio_pin_configure_dt(&button, GPIO_INPUT);

	/* The timers run twice as fast as their bus, unless it is not divided. */
	LL_RCC_GetSystemClocksFreq(&clocks);
	uint32_t timer_hz = clocks.PCLK1_Frequency *
			    (clocks.PCLK1_Frequency == clocks.HCLK_Frequency ? 1 : 2);
	int failed = audio_start(timer_hz);

	if (failed) {
		printk("audio: step %d failed\n", failed);
		return 0;
	}
	k_thread_create(&display_thread, display_stack, K_THREAD_STACK_SIZEOF(display_stack),
			display, NULL, NULL, NULL, K_LOWEST_APPLICATION_THREAD_PRIO, K_FP_REGS,
			K_NO_WAIT);
	k_thread_priority_set(k_current_get(), K_PRIO_COOP(1));
	play();
	return 0;
}
