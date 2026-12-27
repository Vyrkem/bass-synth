cmake_minimum_required(VERSION 3.20.0)
find_package(Zephyr REQUIRED HINTS $ENV{ZEPHYR_BASE})
project(bass_live)

target_sources(app PRIVATE src/main.c src/audio.c)
# -DSELFTEST=1: the DAC plays a low E and the ADC listens to that same pin.
if(SELFTEST)
  target_compile_definitions(app PRIVATE SELFTEST=1)
endif()
include(../rust/bass.cmake)
