/* Uploading a title's icon to a public image host, so Discord can show it.
 *
 * Discord only shows pictures from a public web address, and homebrew apps
 * often have no picture anywhere online. The console has every app's icon, so
 * the payload can put it online itself, for a while: 0x0.st and litterbox
 * keep it 72 hours, uguu.se 3 hours. Nothing stays online for good; the PC app
 * uploads it again shortly before it expires. The PC app also checks that
 * Discord can load the picture and has the payload skip hosts it can't.
 *
 * HTTPS uses BearSSL with Mozilla's root certificates built in (trust_anchors.c).
 * Runs only when the PC app asks (its UPLOAD command), once per icon. */
#include "upload.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <netdb.h>
#include <netinet/in.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>

#include "bearssl.h"
#include "trust_anchors.h"

#define MAX_ICON (4 * 1024 * 1024)
#define BOUNDARY "----presence5-7MA4YWxkTrZu0gW"

int valid_title_id(const char *id) {
    if (id == NULL || strlen(id) != 9) {
        return 0;
    }
    for (int i = 0; i < 9; i++) {
        char c = id[i];
        if (i < 4 ? !(c >= 'A' && c <= 'Z') : !(c >= '0' && c <= '9')) {
            return 0;
        }
    }
    return 1;
}

int icon_path(const char *title_id, char *path, size_t cap, struct stat *st) {
    static const char *places[] = {
        "/user/appmeta/%s/icon0.png",          /* installed apps and games */
        "/system_ex/app/%s/sce_sys/icon0.png", /* mounted ones (ShadowMount and the like) */
        "/user/app/%s/sce_sys/icon0.png",
    };
    if (!valid_title_id(title_id)) {
        return -1;
    }
    for (size_t i = 0; i < sizeof(places) / sizeof(places[0]); i++) {
        snprintf(path, cap, places[i], title_id);
        if (stat(path, st) == 0 && S_ISREG(st->st_mode) && st->st_size > 0 && st->st_size <= MAX_ICON) {
            return 0;
        }
    }
    return -1;
}

static unsigned char *read_file(const char *path, size_t *len) {
    FILE *f = fopen(path, "rb");
    if (f == NULL) {
        return NULL;
    }
    unsigned char *data = malloc(MAX_ICON);
    size_t n = data ? fread(data, 1, MAX_ICON, f) : 0;
    fclose(f);
    if (n == 0) {
        free(data);
        return NULL;
    }
    *len = n;
    return data;
}

/* --- One HTTPS request ------------------------------------------------------------ */

static int sock_read(void *ctx, unsigned char *buf, size_t len) {
    int fd = *(int *)ctx;
    for (;;) {
        ssize_t r = recv(fd, buf, len, 0);
        if (r < 0 && errno == EINTR) {
            continue;
        }
        return r <= 0 ? -1 : (int)r;
    }
}

static int sock_write(void *ctx, const unsigned char *buf, size_t len) {
    int fd = *(int *)ctx;
    for (;;) {
        ssize_t r = send(fd, buf, len, MSG_NOSIGNAL);
        if (r < 0 && errno == EINTR) {
            continue;
        }
        return r <= 0 ? -1 : (int)r;
    }
}

/* connect(), giving up after ms milliseconds (a host that doesn't answer
 * shouldn't hold up the payload for long). */
static int connect_within(int fd, const struct sockaddr *addr, socklen_t len, int ms) {
    int flags = fcntl(fd, F_GETFL, 0);
    fcntl(fd, F_SETFL, flags | O_NONBLOCK);
    int r = connect(fd, addr, len);
    if (r != 0 && errno == EINPROGRESS) {
        struct pollfd p = {.fd = fd, .events = POLLOUT};
        r = -1;
        if (poll(&p, 1, ms) == 1) {
            int err = 0;
            socklen_t err_len = sizeof(err);
            if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &err_len) == 0 && err == 0) {
                r = 0;
            }
        }
    }
    fcntl(fd, F_SETFL, flags);
    return r;
}

static int connect_host(const char *host) {
    struct addrinfo hints = {0}, *res = NULL;
    hints.ai_family = AF_INET;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(host, "443", &hints, &res) != 0 || res == NULL) {
        return -1;
    }
    int fd = -1;
    for (struct addrinfo *a = res; a != NULL; a = a->ai_next) {
        fd = socket(a->ai_family, a->ai_socktype, a->ai_protocol);
        if (fd < 0) {
            continue;
        }
        struct timeval limit = {15, 0};
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &limit, sizeof(limit));
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &limit, sizeof(limit));
        if (connect_within(fd, a->ai_addr, a->ai_addrlen, 5000) == 0) {
            break;
        }
        close(fd);
        fd = -1;
    }
    freeaddrinfo(res);
    return fd;
}

/* POSTs body to https://host/path. Returns the HTTP status (or -1) and the
 * reply's body, NUL-terminated, in reply. */
static int https_post(const char *host, const char *path, const unsigned char *body, size_t body_len,
                      char *reply, size_t reply_cap, char *err, size_t err_cap) {
    /* Static: big, and only one upload runs at a time. */
    static br_ssl_client_context sc;
    static br_x509_minimal_context xc;
    static unsigned char iobuf[BR_SSL_BUFSIZE_BIDI];
    br_sslio_context ioc;

    int fd = connect_host(host);
    if (fd < 0) {
        snprintf(err, err_cap, "can't reach %s", host);
        return -1;
    }
    br_ssl_client_init_full(&sc, &xc, TRUST_ANCHORS, TRUST_ANCHORS_NUM);
    /* The certificate check needs the date: days since 1 January of year 0. */
    time_t now = time(NULL);
    br_x509_minimal_set_time(&xc, (uint32_t)(now / 86400 + 719528), (uint32_t)(now % 86400));
    br_ssl_engine_set_buffer(&sc.eng, iobuf, sizeof(iobuf), 1);
    unsigned char seed[32];
    arc4random_buf(seed, sizeof(seed));
    br_ssl_engine_inject_entropy(&sc.eng, seed, sizeof(seed));
    if (!br_ssl_client_reset(&sc, host, 0)) {
        close(fd);
        snprintf(err, err_cap, "TLS setup failed");
        return -1;
    }
    br_sslio_init(&ioc, &sc.eng, sock_read, &fd, sock_write, &fd);

    char head[512];
    int head_len = snprintf(head, sizeof(head),
                            "POST %s HTTP/1.0\r\nHost: %s\r\nUser-Agent: PS5-Rich-Presence\r\nAccept: */*\r\n"
                            "Content-Type: multipart/form-data; boundary=" BOUNDARY "\r\n"
                            "Content-Length: %zu\r\nConnection: close\r\n\r\n",
                            path, host, body_len);
    if (br_sslio_write_all(&ioc, head, (size_t)head_len) < 0 || br_sslio_write_all(&ioc, body, body_len) < 0 ||
        br_sslio_flush(&ioc) < 0) {
        int e = br_ssl_engine_last_error(&sc.eng);
        close(fd);
        snprintf(err, err_cap, "sending to %s failed (TLS error %d)", host, e);
        return -1;
    }

    size_t got = 0;
    for (;;) {
        if (got + 1 >= reply_cap) {
            break;
        }
        int r = br_sslio_read(&ioc, reply + got, reply_cap - 1 - got);
        if (r < 0) {
            break; /* the server closed the connection: the reply is complete */
        }
        got += (size_t)r;
    }
    br_sslio_close(&ioc);
    close(fd);
    reply[got] = '\0';

    int status = -1;
    if (sscanf(reply, "HTTP/%*d.%*d %d", &status) != 1) {
        snprintf(err, err_cap, "no answer from %s (TLS error %d)", host, br_ssl_engine_last_error(&sc.eng));
        return -1;
    }
    char *body_start = strstr(reply, "\r\n\r\n");
    if (body_start != NULL) {
        memmove(reply, body_start + 4, strlen(body_start + 4) + 1);
    } else {
        reply[0] = '\0';
    }
    return status;
}

/* --- The image hosts ----------------------------------------------------------------- */

static size_t add(unsigned char *buf, size_t at, const void *data, size_t len) {
    memcpy(buf + at, data, len);
    return at + len;
}

/* A multipart form: the text fields, then the file. */
static unsigned char *form(const char *const *fields, const char *file_field, const unsigned char *icon,
                           size_t icon_len, size_t *len) {
    unsigned char *buf = malloc(icon_len + 2048);
    if (buf == NULL) {
        return NULL;
    }
    char part[512];
    size_t at = 0;
    for (int i = 0; fields[i] != NULL; i += 2) {
        int n = snprintf(part, sizeof(part),
                         "--" BOUNDARY "\r\nContent-Disposition: form-data; name=\"%s\"\r\n\r\n%s\r\n", fields[i],
                         fields[i + 1]);
        at = add(buf, at, part, (size_t)n);
    }
    int n = snprintf(part, sizeof(part),
                     "--" BOUNDARY "\r\nContent-Disposition: form-data; name=\"%s\"; filename=\"icon0.png\"\r\n"
                     "Content-Type: image/png\r\n\r\n",
                     file_field);
    at = add(buf, at, part, (size_t)n);
    at = add(buf, at, icon, icon_len);
    at = add(buf, at, "\r\n--" BOUNDARY "--\r\n", strlen("\r\n--" BOUNDARY "--\r\n"));
    *len = at;
    return buf;
}

/* An address the host answered with: https://, no spaces or quotes. */
static int take_url(const char *text, size_t len, char *url, size_t cap) {
    if (len < 12 || len >= cap || strncmp(text, "https://", 8) != 0) {
        return -1;
    }
    for (size_t i = 0; i < len; i++) {
        if (text[i] <= ' ' || text[i] == '"' || text[i] == '<' || text[i] == '>') {
            return -1;
        }
    }
    memcpy(url, text, len);
    url[len] = '\0';
    return 0;
}

/* 0x0.st and litterbox answer with the address alone. */
static int plain_url(const char *reply, char *url, size_t cap) {
    while (*reply == ' ' || *reply == '\r' || *reply == '\n') {
        reply++;
    }
    size_t len = strlen(reply);
    while (len > 0 && (reply[len - 1] == ' ' || reply[len - 1] == '\r' || reply[len - 1] == '\n')) {
        len--;
    }
    return take_url(reply, len, url, cap);
}

/* uguu.se answers {"success":true,"files":[{"url":"https:\/\/..."}]}. */
static int pomf_url(const char *reply, char *url, size_t cap) {
    const char *p = strstr(reply, "\"url\":\"");
    if (p == NULL) {
        return -1;
    }
    p += 7;
    char clean[512];
    size_t n = 0;
    for (; *p != '\0' && *p != '"' && n + 1 < sizeof(clean); p++) {
        if (*p == '\\' && p[1] == '/') {
            continue; /* "\/" is "/" */
        }
        clean[n++] = *p;
    }
    return take_url(clean, n, url, cap);
}

struct host {
    const char *name;
    const char *path;
    const char *fields[5];
    const char *file_field;
    long ttl;
    int json;
};

static const struct host HOSTS[] = {
    {"0x0.st", "/", {"expires", "72", NULL}, "file", 72 * 3600, 0},
    {"litterbox.catbox.moe", "/resources/internals/api.php", {"reqtype", "fileupload", "time", "72h", NULL},
     "fileToUpload", 72 * 3600, 0},
    {"uguu.se", "/upload", {NULL}, "files[]", 3 * 3600, 1},
};

/* Whether name is in the comma-separated list. */
static int listed(const char *list, const char *name) {
    size_t n = strlen(name);
    for (const char *p = list; p != NULL && *p != '\0';) {
        const char *end = strchr(p, ',');
        size_t len = end ? (size_t)(end - p) : strlen(p);
        if (len == n && strncmp(p, name, n) == 0) {
            return 1;
        }
        p = end ? end + 1 : NULL;
    }
    return 0;
}

int upload_icon(const char *title_id, const char *skip, char *url, size_t url_cap, long *ttl, char *err, size_t err_cap) {
    char path[160];
    struct stat st;
    if (icon_path(title_id, path, sizeof(path), &st) != 0) {
        snprintf(err, err_cap, "no icon on the console for %s", title_id);
        return -1;
    }
    size_t icon_len = 0;
    unsigned char *icon = read_file(path, &icon_len);
    if (icon == NULL) {
        snprintf(err, err_cap, "can't read %s", path);
        return -1;
    }
    static char reply[4096];
    char why[160] = "";
    int ok = -1;
    for (size_t i = 0; i < sizeof(HOSTS) / sizeof(HOSTS[0]) && ok != 0; i++) {
        const struct host *h = &HOSTS[i];
        if (listed(skip, h->name)) {
            continue;
        }
        size_t body_len = 0;
        unsigned char *body = form(h->fields, h->file_field, icon, icon_len, &body_len);
        if (body == NULL) {
            snprintf(why, sizeof(why), "out of memory");
            break;
        }
        int status = https_post(h->name, h->path, body, body_len, reply, sizeof(reply), why, sizeof(why));
        free(body);
        if (status >= 200 && status < 300) {
            ok = h->json ? pomf_url(reply, url, url_cap) : plain_url(reply, url, url_cap);
            if (ok == 0) {
                *ttl = h->ttl;
            } else {
                snprintf(why, sizeof(why), "%s gave no address", h->name);
            }
        } else if (status >= 0) {
            snprintf(why, sizeof(why), "%s answered HTTP %d", h->name, status);
        }
    }
    free(icon);
    if (ok != 0) {
        snprintf(err, err_cap, "%s", why[0] ? why : "no image host took the icon");
    }
    return ok;
}
