// Firmware version and the homebrew enabler (HEN) that is running.
//
// The firmware comes from the kernel (kernel_get_fw_version: 0x04030000 is 4.03).
//
// The HEN is recognised by the names of the processes it leaves running, as
// the kernel lists them (ki_comm, at most 19 characters):
//   etaHEN    "etaHEN Utility Daemon", "etaHEN Critical services"
//             (seen as "etaHEN Utility Daem", "etaHEN Critical ser")
//   onionHEN  "onion_daemon.elf", "onion_util.elf", "onion_elfldr.elf"
//   kstuff    "kstuff.elf" run on its own (fake PKG and homebrew support). etaHEN
//             and onionHEN start kstuff themselves, so it is only reported
//             when neither of them is running.
// These are the names each project looks for itself. The names are set with
// thr_set_name, so both the process name (ki_comm) and the thread name
// (ki_tdname) are checked.
//
// A payload loader (elfldr.elf, which exploits such as Relapse start) is
// reported too. Which exploit started it can't be seen: they all leave the
// same loader behind.

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <unistd.h>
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
    {"kstuff", {"kstuff", NULL}},  // keep last: only when no full HEN is running
};
#define NHENS (sizeof(hens) / sizeof(hens[0]))

static bool name_has(const struct kinfo_proc* kp, const char* what) {
    return strstr(kp->ki_comm, what) != NULL || strstr(kp->ki_tdname, what) != NULL;
}

void sysinfo(char* out, size_t out_size, bool debug) {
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
    bool loader = false;
#ifndef HOST_TEST
    // Seeing every process may need the shell's privileges.
    pid_t self = getpid();
    uint64_t authid = kernel_get_ucred_authid(self);
    uint8_t caps[16], all[16];
    memset(all, 0xff, sizeof(all));
    kernel_get_ucred_caps(self, caps);
    kernel_set_ucred_authid(self, 0x4800000000010003ull);
    kernel_set_ucred_caps(self, all);
#endif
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
                if (name_has(kp, hens[h].procs[i])) {
                    found[h] = true;
                }
            }
        }
        if (name_has(kp, "elfldr")) {
            loader = true;
        }
        if (debug && at + 64 < out_size) {
            at += (size_t)snprintf(out + at, out_size - at, "PROC %d %.19s | %.16s\n", (int)kp->ki_pid,
                                   kp->ki_comm, kp->ki_tdname);
        }
    }
    free(buf);
#ifndef HOST_TEST
    kernel_set_ucred_authid(self, authid);
    kernel_set_ucred_caps(self, caps);
#endif
    if (loader && at < out_size) {
        at += (size_t)snprintf(out + at, out_size - at, "LOADER elfldr\n");
    }

    bool any = false;
    for (size_t h = 0; h < NHENS && at < out_size; h++) {
        if (h == NHENS - 1 && any) {
            break;  // kstuff, started by the HEN already reported
        }
        if (found[h]) {
            at += (size_t)snprintf(out + at, out_size - at, "HEN %s\n", hens[h].name);
            any = true;
        }
    }
    if (!any && at < out_size) {
        snprintf(out + at, out_size - at, "HEN none\n");
    }
}
