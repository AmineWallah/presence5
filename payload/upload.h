#pragma once
#include <stddef.h>
#include <sys/stat.h>

/* A title ID such as PPSA01444 or CUSA00900 (and nothing that could escape a path). */
int valid_title_id(const char *id);

/* Where the console keeps a title's icon. 0 and the path and its file details,
 * or -1 when there is none. */
int icon_path(const char *title_id, char *path, size_t cap, struct stat *st);

/* Uploads a title's icon to a public image host, for Discord. skip lists
 * hosts not to use, comma-separated ("catbox.moe,uguu.se"), or is NULL: the
 * PC app passes the hosts Discord turned out not to load pictures from.
 * 0 on success, with the address in url and how long the host keeps it in
 * ttl (seconds; 0 = for good). -1 on failure, with the reason in err. */
int upload_icon(const char *title_id, const char *skip, char *url, size_t url_cap, long *ttl, char *err, size_t err_cap);
