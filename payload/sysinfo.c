// Firmware version and the homebrew enabler (HEN) that is running.
//
// The firmware comes from the kernel (kernel_get_fw_version: 0x04030000 is 4.03).
//
// The HEN is recognised by the names of the processes it leaves running, as
// the kernel lists them (ki_comm, at most 19 characters):
//   etaHEN    "etaHEN Utility Daemon", "etaHEN Critical services"
//             (seen as "etaHEN Utility Daem", "etaHEN Critical ser")
//   onionHEN  "onion_daemon.elf", "onion_util.elf", "onion_elfldr.elf"
// These are the names each project looks for itself.

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/sysctl.h>
#include <sys/user.h>

#include "sysinfo.h"

#ifndef HOST_TEST
#include <ps5/kernel.h>
#endif

static const struct {
    const char* name;      // shown on Discord
    const char* procs[4];  // process names that give it away (substrings)
} hens[] = {
    {"etaHEN", {"etaHEN", NULL}},
    {"onionHEN", {"onion_daemon", "onion_util", "onion_elfldr", NULL}},
};
#define NHENS (sizeof(hens) / sizeof(hens[0]))

void sysinfo(char* out, size_t out_size) {
    size_t at = 0;
    out[0] = '\0';
#ifndef HOST_TEST
    uint32_t fw = kernel_get_fw_version();
#else
    uint32_t fw = getenv("FAKE_FW") ? (uint32_t)strtoul(getenv("FAKE_FW"), NULL, 16) : 0;
#endif
    if (fw != 0) {
        at += (size_t)snprintf(out + at, out_size - at, "FW %x.%02x\n", (fw >> 24) & 0xff, (fw >> 16) & 0xff);
    }

    bool found[NHENS] = {false};
    int mib[4] = {CTL_KERN, KERN_PROC, KERN_PROC_PROC, 0};
    size_t len = 0;
    char* buf = NULL;
    if (sysctl(mib, 4, NULL, &len, NULL, 0) == 0 && len > 0) {
        len += len / 4;
        buf = malloc(len);
        if (buf && sysctl(mib, 4, buf, &len, NULL, 0) != 0) {
            free(buf);
            buf = NULL;
        }
    }
    for (char* p = buf; p != NULL && p + sizeof(int) <= buf + len;) {
        struct kinfo_proc* kp = (struct kinfo_proc*)p;
        if (kp->ki_structsize <= 0) {
            break;
        }
        p += kp->ki_structsize;
        for (size_t h = 0; h < NHENS; h++) {
            for (int i = 0; hens[h].procs[i] != NULL; i++) {
                if (strstr(kp->ki_comm, hens[h].procs[i]) != NULL) {
                    found[h] = true;
                }
            }
        }
    }
    free(buf);

    bool any = false;
    for (size_t h = 0; h < NHENS && at < out_size; h++) {
        if (found[h]) {
            at += (size_t)snprintf(out + at, out_size - at, "HEN %s\n", hens[h].name);
            any = true;
        }
    }
    if (!any && at < out_size) {
        snprintf(out + at, out_size - at, "HEN none\n");
    }
}
