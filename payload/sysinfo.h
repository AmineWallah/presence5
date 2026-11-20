#pragma once
#include <stddef.h>

// The console's firmware and which homebrew enabler is running. Lines:
//   FW 4.03
//   HEN etaHEN | HEN onionHEN | HEN none     (one HEN line per enabler found)
void sysinfo(char* out, size_t out_size);
