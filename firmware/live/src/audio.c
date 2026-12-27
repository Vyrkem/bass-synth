/* TIM6 starts each conversion of the ADC and each output of the DAC, so the
 * sampling is regular whatever the processor does. The interrupt at the end of
 * the conversion only moves the samples.
 */
#include "audio.h"

#include <soc.h>
#include <stm32_ll_adc.h>
#include <stm32_ll_bus.h>
#include <stm32_ll_dac.h>
#include <stm32_ll_gpio.h>
#include <stm32_ll_rcc.h>
#include <stm32_ll_tim.h>
#include <zephyr/irq.h>
#include <zephyr/kernel.h>

#ifdef SELFTEST
#define ADC_CHANNEL LL_ADC_CHANNEL_19 /* PA5, the output itself */
#else
#define ADC_CHANNEL LL_ADC_CHANNEL_15 /* PA3 */
#endif

static uint16_t in[2][BLOCK], out[2][BLOCK];
static volatile uint32_t half; /* being filled and played by the interrupt */
static uint32_t position;
static K_SEM_DEFINE(ready, 0, 1);
volatile uint32_t audio_late, audio_samples;

static void on_sample(const void *arg)
{
	ARG_UNUSED(arg);
	in[half][position] = LL_ADC_REG_ReadConversionData16(ADC1); /* clears the flag */
	LL_DAC_ConvertData12RightAligned(DAC1, LL_DAC_CHANNEL_2, out[half][position]);
	audio_samples++;
	if (++position == BLOCK) {
		position = 0;
		half ^= 1;
		if (k_sem_count_get(&ready)) {
			audio_late++;
		}
		k_sem_give(&ready);
	}
}

const uint16_t *audio_wait(void)
{
	return k_sem_take(&ready, K_SECONDS(1)) ? NULL : in[half ^ 1];
}

uint16_t *audio_out(void)
{
	return out[half ^ 1];
}

int audio_start(uint32_t timer_hz)
{
	for (int i = 0; i < BLOCK; i++) {
		out[0][i] = out[1][i] = 2048;
	}

	LL_AHB4_GRP1_EnableClock(LL_AHB4_GRP1_PERIPH_GPIOA);
	LL_AHB1_GRP1_EnableClock(LL_AHB1_GRP1_PERIPH_ADC12);
	LL_APB1_GRP1_EnableClock(LL_APB1_GRP1_PERIPH_DAC12 | LL_APB1_GRP1_PERIPH_TIM6);
	LL_GPIO_SetPinMode(GPIOA, LL_GPIO_PIN_3, LL_GPIO_MODE_ANALOG);
	LL_GPIO_SetPinPull(GPIOA, LL_GPIO_PIN_3, LL_GPIO_PULL_NO);
	LL_GPIO_SetPinMode(GPIOA, LL_GPIO_PIN_5, LL_GPIO_MODE_ANALOG);
	LL_GPIO_SetPinPull(GPIOA, LL_GPIO_PIN_5, LL_GPIO_PULL_NO);

	/* DAC, at rest in the middle. */
	LL_DAC_SetTriggerSource(DAC1, LL_DAC_CHANNEL_2, LL_DAC_TRIG_EXT_TIM6_TRGO);
	LL_DAC_ConvertData12RightAligned(DAC1, LL_DAC_CHANNEL_2, 2048);
	LL_DAC_Enable(DAC1, LL_DAC_CHANNEL_2);
	k_busy_wait(20);
	LL_DAC_EnableTrigger(DAC1, LL_DAC_CHANNEL_2);

	/* ADC, clocked by the 64 MHz internal oscillator divided by 4. */
	LL_RCC_HSI_Enable();
	if (!WAIT_FOR(LL_RCC_HSI_IsReady(), 1000, k_busy_wait(1))) {
		return 1;
	}
	LL_RCC_SetCLKPClockSource(LL_RCC_CLKP_CLKSOURCE_HSI);
	LL_RCC_SetADCClockSource(LL_RCC_ADC_CLKSOURCE_CLKP);
	LL_ADC_SetCommonClock(ADC12_COMMON, LL_ADC_CLOCK_ASYNC_DIV4);
	LL_ADC_DisableDeepPowerDown(ADC1);
	LL_ADC_EnableInternalRegulator(ADC1);
	k_busy_wait(20);
	LL_ADC_SetBoostMode(ADC1, LL_ADC_BOOST_MODE_25MHZ);
	LL_ADC_SetChannelSingleDiff(ADC1, ADC_CHANNEL, LL_ADC_SINGLE_ENDED);
	LL_ADC_StartCalibration(ADC1, LL_ADC_CALIB_OFFSET_LINEARITY, LL_ADC_SINGLE_ENDED);
	if (!WAIT_FOR(!LL_ADC_IsCalibrationOnGoing(ADC1), 200000, k_busy_wait(10))) {
		return 2;
	}
	k_busy_wait(5);
	LL_ADC_ClearFlag_ADRDY(ADC1);
	LL_ADC_Enable(ADC1);
	if (!WAIT_FOR(LL_ADC_IsActiveFlag_ADRDY(ADC1), 1000, k_busy_wait(1))) {
		return 3;
	}
	LL_ADC_SetResolution(ADC1, LL_ADC_RESOLUTION_16B);
	LL_ADC_SetChannelPreselection(ADC1, ADC_CHANNEL);
	LL_ADC_REG_SetSequencerLength(ADC1, LL_ADC_REG_SEQ_SCAN_DISABLE);
	LL_ADC_REG_SetSequencerRanks(ADC1, LL_ADC_REG_RANK_1, ADC_CHANNEL);
	LL_ADC_SetChannelSamplingTime(ADC1, ADC_CHANNEL, LL_ADC_SAMPLINGTIME_64CYCLES_5);
	LL_ADC_REG_SetTriggerSource(ADC1, LL_ADC_REG_TRIG_EXT_TIM6_TRGO);
	LL_ADC_REG_SetTriggerEdge(ADC1, LL_ADC_REG_TRIG_EXT_RISING);
	LL_ADC_REG_SetOverrun(ADC1, LL_ADC_REG_OVR_DATA_OVERWRITTEN);
	LL_ADC_EnableIT_EOC(ADC1);
	IRQ_CONNECT(ADC_IRQn, 1, on_sample, NULL, 0);
	irq_enable(ADC_IRQn);
	LL_ADC_REG_StartConversion(ADC1);

	LL_TIM_SetPrescaler(TIM6, 0);
	LL_TIM_SetAutoReload(TIM6, (timer_hz + SAMPLE_RATE / 2) / SAMPLE_RATE - 1);
	LL_TIM_SetTriggerOutput(TIM6, LL_TIM_TRGO_UPDATE);
	LL_TIM_EnableCounter(TIM6);
	return 0;
}
