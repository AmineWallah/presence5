#include <stdio.h>
#include <string.h>
#include <unistd.h>
#include <errno.h>
#include <signal.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <poll.h>
#include <time.h>
#include <stdbool.h>

#define SERVER_PORT 8000
#define POLL_INTERVAL_MS 2000
#define CLIENT_TIMEOUT_SEC 2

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
    strncpy(req.message, message, sizeof req.message - 1);

    return sceKernelSendNotificationRequest(0, &req, sizeof req, 0);
}

// Opens the listening socket. Returns its fd, or -1 if any step failed.
static int create_server(void)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd == -1) {
        return -1;
    }

    int opt = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &opt, sizeof(opt));

    struct sockaddr_in server_addr = {0};
    server_addr.sin_family = AF_INET;
    server_addr.sin_port = htons(SERVER_PORT);
    server_addr.sin_addr.s_addr = htonl(INADDR_ANY);

    if (bind(fd, (struct sockaddr *)&server_addr, sizeof(server_addr)) != 0 ||
        listen(fd, 1) != 0) {
        close(fd);
        return -1;
    }

    return fd;
}

// Keeps a client that vanished mid-request (for example when the console
// goes to rest mode) from blocking the loop forever.
static void set_client_timeouts(int client)
{
    struct timeval tv = {0};
    tv.tv_sec = CLIENT_TIMEOUT_SEC;
    setsockopt(client, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
    setsockopt(client, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
}

int main(void) {
    // A client that disconnects mid-send must not kill the payload.
    signal(SIGPIPE, SIG_IGN);

    notify("Payload sent");
    char line[64]; // Holds finished message to send

    int fd = create_server();
    if (fd == -1) {
        notify("Server failed to start");
        return 1;
    }
    notify("Server initialized");

    // Game detection part
    char current[32] = "";
    time_t start_sec = 0;
    struct timespec now;
    bool title_error_shown = false;
    bool restart_error_shown = false;

    int running = 1;
    while (running) {
        char seen[32] = "";
        int bigAppId = sceSystemServiceGetAppIdOfRunningBigApp();

        if (bigAppId >= 0) {
            if (sceSystemServiceGetAppTitleId(bigAppId, seen) != 0) {
                // Notify once per failure streak, not on every loop.
                if (!title_error_shown) {
                    notify("Failed to get title id");
                    title_error_shown = true;
                }
                seen[0] = '\0';
            } else {
                title_error_shown = false;
            }
        }

        if (strcmp(seen, current) != 0) {
            strcpy(current, seen);
            clock_gettime(CLOCK_MONOTONIC, &now);
            start_sec = now.tv_sec;
        }

        // Rest mode tears down the network stack, which leaves the listening
        // socket dead. Rebuild it once the network is back.
        if (fd == -1) {
            fd = create_server();
            if (fd == -1) {
                if (!restart_error_shown) {
                    notify("Waiting for network...");
                    restart_error_shown = true;
                }
                sleep(POLL_INTERVAL_MS / 1000);
                continue;
            }
            restart_error_shown = false;
            notify("Server restarted");
        }

        struct pollfd pfd = {0};
        pfd.fd = fd;
        pfd.events = POLLIN;

        int ready = poll(&pfd, 1, POLL_INTERVAL_MS);
        if (ready < 0) {
            if (errno != EINTR) {
                close(fd);
                fd = -1;
            }
            continue;
        }
        if (ready == 0) {
            continue;
        }
        if (pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) {
            close(fd);
            fd = -1;
            continue;
        }
        if (!(pfd.revents & POLLIN)) {
            continue;
        }

        // Last step
        int client = accept(fd, NULL, NULL);
        if (client < 0) {
            // A failed accept on a socket poll said was readable means the
            // listener is broken (this is what happens after rest mode).
            // Spamming a notification here in a tight loop is what used to
            // crash the console, so rebuild the socket quietly instead.
            if (errno != EINTR && errno != EAGAIN && errno != EWOULDBLOCK) {
                close(fd);
                fd = -1;
            }
            continue;
        }

        set_client_timeouts(client);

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
                            if (send(client, buf, n_file, MSG_NOSIGNAL) < 0) {
                                break;
                            }
                        }
                        fclose(f);
                    }

                }
            }
        }

        close(client);
    }

    if (fd != -1) {
        close(fd);
    }
    notify("Server closed");

    return 0;
}
