#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <poll.h>
#include <time.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <dirent.h>
#include <sys/stat.h>

typedef struct notify_request {
    char useless1[45];
    char message[3075];
} notify_request_t;

int sceSystemServiceGetAppIdOfRunningBigApp(void);
int sceSystemServiceGetAppTitleId(int app_id, char *title_id);
int sceKernelSendNotificationRequest(int, notify_request_t*, size_t, int);

int notify(const char* message)
{
    notify_request_t req;

    bzero(&req, sizeof req);
    strncpy(req.message, message, sizeof req.message);

    return sceKernelSendNotificationRequest(0, &req, sizeof req, 0);
}

// ---------------------------------------------------------------------------
// Movie discs. The client asks "DISC" while the Blu-ray player (NPXS40140) runs.
// Reply, one item per line:
//   TYPE BD | TYPE DVD | TYPE NONE
//   NAME <title from the disc's BDMV/META/DL/bdmt_*.xml>   (BD, if present)
//   DURATION <seconds of the longest playlist>              (BD, if found)
// ---------------------------------------------------------------------------

static const char* disc_roots[] = {
    "/mnt/disc",
    "/mnt/sandbox/NPXS40140_000/disc",
};

static bool is_dir(const char* path) {
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static const char* find_disc_root(const char* sub) {
    char path[256];
    for (size_t i = 0; i < sizeof(disc_roots) / sizeof(disc_roots[0]); i++) {
        snprintf(path, sizeof(path), "%s/%s", disc_roots[i], sub);
        if (is_dir(path)) {
            return disc_roots[i];
        }
    }
    return NULL;
}

// Copies the text of the first <di:name> element of an XML file into out.
static bool read_bdmt_name(const char* path, char* out, size_t out_size) {
    FILE* f = fopen(path, "rb");
    if (f == NULL) {
        return false;
    }
    static char buf[65536];
    size_t n = fread(buf, 1, sizeof(buf) - 1, f);
    fclose(f);
    buf[n] = '\0';

    char* start = strstr(buf, "<di:name>");
    if (start == NULL) {
        return false;
    }
    start += strlen("<di:name>");
    char* end = strstr(start, "</di:name>");
    if (end == NULL || end == start) {
        return false;
    }
    size_t len = (size_t)(end - start);
    if (len >= out_size) {
        len = out_size - 1;
    }
    for (size_t i = 0; i < len; i++) {
        char c = start[i];
        out[i] = (c == '\n' || c == '\r' || c == '\t') ? ' ' : c;
    }
    out[len] = '\0';
    return true;
}

static bool disc_name(const char* root, char* out, size_t out_size) {
    char dir[256], path[512];
    snprintf(dir, sizeof(dir), "%s/BDMV/META/DL", root);

    snprintf(path, sizeof(path), "%s/bdmt_eng.xml", dir);
    if (read_bdmt_name(path, out, out_size)) {
        return true;
    }
    DIR* d = opendir(dir);
    if (d == NULL) {
        return false;
    }
    bool found = false;
    struct dirent* e;
    while (!found && (e = readdir(d)) != NULL) {
        if (strncmp(e->d_name, "bdmt_", 5) == 0 && strstr(e->d_name, ".xml") != NULL) {
            snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
            found = read_bdmt_name(path, out, out_size);
        }
    }
    closedir(d);
    return found;
}

static uint32_t be32(const unsigned char* p) {
    return ((uint32_t)p[0] << 24) | ((uint32_t)p[1] << 16) | ((uint32_t)p[2] << 8) | p[3];
}

static uint16_t be16(const unsigned char* p) {
    return (uint16_t)((p[0] << 8) | p[1]);
}

// Length of one .mpls playlist in seconds: the sum of its play items.
static long mpls_seconds(const char* path) {
    FILE* f = fopen(path, "rb");
    if (f == NULL) {
        return 0;
    }
    static unsigned char buf[65536];
    size_t n = fread(buf, 1, sizeof(buf), f);
    fclose(f);
    if (n < 20 || memcmp(buf, "MPLS", 4) != 0) {
        return 0;
    }
    uint32_t pl = be32(buf + 8);  // PlayList() start
    if (pl + 10 > n) {
        return 0;
    }
    uint16_t items = be16(buf + pl + 6);
    size_t pos = pl + 10;
    uint64_t ticks = 0;  // 45 kHz
    for (uint16_t i = 0; i < items; i++) {
        if (pos + 22 > n) {
            break;
        }
        uint16_t len = be16(buf + pos);
        uint32_t in = be32(buf + pos + 14);
        uint32_t out = be32(buf + pos + 18);
        if (out > in) {
            ticks += out - in;
        }
        pos += 2 + (size_t)len;
    }
    return (long)(ticks / 45000);
}

// The main feature is usually the longest playlist. Anything over five hours
// is skipped: some discs carry decoy playlists with nonsense lengths.
static long disc_duration(const char* root) {
    char dir[256], path[512];
    snprintf(dir, sizeof(dir), "%s/BDMV/PLAYLIST", root);
    DIR* d = opendir(dir);
    if (d == NULL) {
        return 0;
    }
    long best = 0;
    struct dirent* e;
    while ((e = readdir(d)) != NULL) {
        if (strstr(e->d_name, ".mpls") == NULL) {
            continue;
        }
        snprintf(path, sizeof(path), "%s/%s", dir, e->d_name);
        long s = mpls_seconds(path);
        if (s > best && s <= 5 * 3600) {
            best = s;
        }
    }
    closedir(d);
    return best;
}

static void send_disc_info(int client) {
    char out[512];
    const char* root = find_disc_root("BDMV");
    if (root != NULL) {
        char name[256] = "";
        int len = snprintf(out, sizeof(out), "TYPE BD\n");
        if (disc_name(root, name, sizeof(name))) {
            len += snprintf(out + len, sizeof(out) - len, "NAME %s\n", name);
        }
        long seconds = disc_duration(root);
        if (seconds > 0 && len < (int)sizeof(out)) {
            snprintf(out + len, sizeof(out) - len, "DURATION %ld\n", seconds);
        }
    } else if (find_disc_root("VIDEO_TS") != NULL) {
        snprintf(out, sizeof(out), "TYPE DVD\n");
    } else {
        snprintf(out, sizeof(out), "TYPE NONE\n");
    }
    send(client, out, strlen(out), MSG_NOSIGNAL);
}

int main(void) {
    notify("Payload sent");
    char line[64]; // Holds finished message to send

    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd == -1) {
        notify("Socket failed");
        return 1;
    }

    struct sockaddr_in server_addr = {0};
    server_addr.sin_family = AF_INET;
    server_addr.sin_port = htons(8000);
    server_addr.sin_addr.s_addr = htonl(INADDR_ANY);

    int opt = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));

    // Server initialization
    if (bind(fd, (struct sockaddr *)&server_addr, sizeof(server_addr)) != 0) {
        notify("Bind failed");
        return 1;
    }

    if (listen(fd, 1) != 0) {
        notify("Listen failed");
        return 1;
    }
    notify("Server initialized");



    // Game detection part
    char current[32] = "";
    time_t start_sec = 0;
    struct timespec now;

    struct pollfd pfd = {0};
    pfd.fd = fd;
    pfd.events = POLLIN;
    int running = 1;
    while (running) {
        char seen[32] = "";
        int bigAppId = sceSystemServiceGetAppIdOfRunningBigApp();

        if (bigAppId >= 0) {
            if (sceSystemServiceGetAppTitleId(bigAppId, seen) != 0) {
                notify("Failed to get title id");
                seen[0] = '\0';
            }
        }

        if (strcmp(seen, current) != 0) {
            strcpy(current, seen);
            clock_gettime(CLOCK_MONOTONIC, &now);
            start_sec = now.tv_sec;
        }

        int ready = poll(&pfd, 1, 2000);
        if (ready <= 0 || !(pfd.revents & POLLIN)) {
            continue;
        }

        // Last step
        int client = accept(fd, NULL, NULL);
        if (client < 0) {
            notify("Accept failed");
            continue;
        }

        if (current[0] == '\0') {
            snprintf(line, sizeof(line), "IDLE\n");
        } else {
            clock_gettime(CLOCK_MONOTONIC, &now);
            long elapsed = (long)(now.tv_sec - start_sec);
            snprintf(line, sizeof(line), "GAME %s %ld\n", current, elapsed);
        }

        send(client, line, strlen(line), MSG_NOSIGNAL);

        struct pollfd cfd = {0};
        cfd.fd = client;
        cfd.events = POLLIN;

        if (poll(&cfd, 1, 200) > 0 && (cfd.revents & POLLIN)) {
            char cmd[16];
            ssize_t n = recv(client, cmd, sizeof(cmd) - 1, 0);
            if (n > 0) {
                cmd[n] = '\0';
                if (strncmp(cmd, "QUIT", 4) == 0) {
                    running = 0;

                } else if (strncmp(cmd, "PARAM", 5) == 0 && current[0] != '\0') {
                    char path[128];
                    char buf[1024];

                    snprintf(path, sizeof(path), "/user/appmeta/%s/param.json", current);
                    FILE* f = fopen(path, "rb");
                    size_t n_file;

                    if (f != NULL) {
                        while ((n_file = fread(buf, 1, sizeof(buf), f)) > 0) {
                            send(client, buf, n_file, MSG_NOSIGNAL);
                        }
                        fclose(f);
                    }

                } else if (strncmp(cmd, "DISC", 4) == 0) {
                    send_disc_info(client);
                }
            }
        }

        close(client);
    }

    close(fd);
    notify("Server closed");

    return 0;
}