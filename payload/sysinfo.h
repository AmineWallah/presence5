#pragma once
#include <stddef.h>

// The console's firmware and which homebrew enabler is running. Lines:
//   FW 4.03
//   LOADER elfldr                            (a payload loader is running)
//   HEN etaHEN | HEN onionHEN | HEN none     (one HEN line per enabler found)
// With debug, first a "PROC <pid> <process name> | <thread name>" line per process.
#include <stdbool.h>
void sysinfo(char* out, size_t out_size, bool debug);
