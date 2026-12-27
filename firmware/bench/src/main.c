/* Times the engine on the board: cycles per audio block, for every preset. */

#include <math.h>
#include <zephyr/kernel.h>
#include <zephyr/sys/printk.h>
#include <zephyr/timing/timing.h>

#define SAMPLE_RATE 48000
#define BLOCK 64
#define BLOCKS (SAMPLE_RATE / BLOCK) /* one second */
#define NOTE_HZ 41.2f                /* open E: 28.01 */

#include "bass.h"

FUNC_NORETURN void bass_panic(void)
{
	printk("PANIC in Rust (out of memory?)\n");
	k_panic();
	CODE_UNREACHABLE;
}

static float in[BLOCK];
static float out[2 * BLOCK];

static void pluck(int block)
{
	for (int i = 0; i < BLOCK; i++) {
		float t = (float)(block * BLOCK + i) / SAMPLE_RATE;
		float sum = 0.0f;

		for (int h = 1; h <= 4; h++) {
			float cycles = NOTE_HZ * h * t;

			sum += sinf(6.2831853f * (cycles - floorf(cycles))) / h;
		}
		in[i] = 0.3f * sum * expf(-t);
	}
}

static void run(size_t index)
{
	char name[24];
	uint64_t total = 0, worst = 0;
	uint64_t budget = timing_freq_get() * BLOCK / SAMPLE_RATE;
	struct bass *b = bass_new(index, SAMPLE_RATE);

	bass_name(index, name, sizeof(name));
	for (int block = 0; block < BLOCKS; block++) {
		pluck(block);
		timing_t start = timing_counter_get();

		bass_process(b, in, out, BLOCK);
		timing_t end = timing_counter_get();
		uint64_t cycles = timing_cycles_get(&start, &end);

		total += cycles;
		worst = MAX(worst, cycles);
	}
	uint32_t mean_pm = (uint32_t)(1000 * total / BLOCKS / budget);
	uint32_t worst_pm = (uint32_t)(1000 * worst / budget);

	printk("%-15s mean %7u (%3u.%u%%)  worst %7u (%3u.%u%%)  note %d\n", name,
	       (uint32_t)(total / BLOCKS), mean_pm / 10, mean_pm % 10, (uint32_t)worst,
	       worst_pm / 10, worst_pm % 10, bass_note(b));
	bass_free(b);
}

int main(void)
{
	timing_init();
	timing_start();
	while (1) {
		printk("\n%u MHz, blocks of %d at %d Hz\n",
		       (uint32_t)(timing_freq_get() / 1000000), BLOCK, SAMPLE_RATE);
		for (size_t i = 0; i < bass_count(); i++) {
			run(i);
		}
		printk("END\n");
		k_msleep(3000);
	}
	return 0;
}
