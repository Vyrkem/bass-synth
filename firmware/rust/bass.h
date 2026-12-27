/* The engine, from Rust. Presets are numbered from 0. */
#pragma once
#include <stddef.h>

struct bass;
size_t bass_count(void);
void bass_name(size_t index, char *out, size_t len);
float bass_level(size_t index);
struct bass *bass_new(size_t index, float sample_rate);
/* `out` is stereo: twice `len`. */
void bass_process(struct bass *b, const float *in, float *out, size_t len);
/* In hundredths of a semitone, -1 if none. */
int bass_note(const struct bass *b);
void bass_free(struct bass *b);
