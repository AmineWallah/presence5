#pragma once
#include <stdbool.h>
#include <stddef.h>

// The drive the raw reader opens when the disc isn't mounted anywhere visible.
extern const char* disc_device;

// Describes the disc in the drive, one item per line:
//   TYPE BD | TYPE DVD | TYPE DISC | TYPE NONE
//   NAME <title>        (Blu-ray, from BDMV/META/DL/bdmt_*.xml)
//   DURATION <seconds>  (Blu-ray, the longest playlist)
//   LABEL <volume name> (read off the drive)
// With debug, also MOUNT/ROOT/DEVICE lines saying where it looked.
void disc_info(char* out, size_t out_size, bool debug);

// Which Blu-ray stream files are being read, one per line:
//   STREAM <clip> <offset> <size> <pid>
// With debug, a PROBE line with counts.
void disc_position(char* out, size_t out_size, bool debug);

// Diagnostic: every process's open files with their offsets.
void disc_dump(char* out, size_t out_size);
