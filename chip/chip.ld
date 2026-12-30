/* The way in puts the file at 0x40020000. The job follows at 0x40028000, see job.rs.
   Buffers for the storage controller and USB start at 0x40030000, see main.rs. */
MEMORY { RAM (rwx) : ORIGIN = 0x40020000, LENGTH = 0x8000 }
ENTRY(_start)
SECTIONS
{
    .text : { KEEP(*(.text.start)) *(.text*) } > RAM
    .rodata : { *(.rodata*) } > RAM
    .data : { *(.data*) . = ALIGN(16); } > RAM
    .bss (NOLOAD) : { . = ALIGN(16); __bss_start = .; *(.bss*) *(COMMON) . = ALIGN(16); __bss_end = .; } > RAM
    /DISCARD/ : { *(.ARM.exidx*) *(.ARM.extab*) *(.ARM.attributes) *(.comment) *(.interp) }
}
