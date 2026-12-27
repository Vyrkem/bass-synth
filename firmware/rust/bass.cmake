# Builds the engine for the Cortex-M7 and links it to `app`.
# Cargo itself knows what has to be rebuilt.
set(RUST_TARGET thumbv7em-none-eabihf)
set(RUST_OUT ${CMAKE_BINARY_DIR}/cargo)
set(RUST_LIB ${RUST_OUT}/${RUST_TARGET}/release/libbass.a)
add_custom_target(rust_bass
  COMMAND ${CMAKE_COMMAND} -E env --unset=CC --unset=CFLAGS
          RUSTFLAGS=-Ctarget-cpu=cortex-m7
          cargo build --release --target ${RUST_TARGET} --target-dir ${RUST_OUT}
  WORKING_DIRECTORY ${CMAKE_CURRENT_LIST_DIR}
  BYPRODUCTS ${RUST_LIB}
  USES_TERMINAL
)
add_dependencies(app rust_bass)
target_link_libraries(app PRIVATE ${RUST_LIB})
target_include_directories(app PRIVATE ${CMAKE_CURRENT_LIST_DIR})
