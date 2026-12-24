#pragma once
#ifdef __cplusplus
extern "C" {
#endif
/* The library is built by `cargo build --release -p ebo-db` (libebo_db).
 * Strings are NUL-terminated UTF-8. Threads may share a database, and many
 * programs may open the same directory, also while `ebo-db serve` runs on it.
 * Every returned string is JSON, {"ok":...} or {"error":"..."}, except the
 * reason of a failed open, which is plain text. Free each one once. */
typedef struct ebo_db ebo_db;
/* Opens the database in a directory, or makes an empty one, unless read_only.
 * Returns NULL on failure and sets *error, when error is not NULL. */
ebo_db *ebo_db_open_v1(const char *path, int read_only, char **error);
/* ok: SPARQL JSON results for SELECT and ASK, N-Triples text for CONSTRUCT
 * and DESCRIBE. */
char *ebo_db_query_v1(const ebo_db *db, const char *sparql);
/* ok: null. The update is on disk once this returns. */
char *ebo_db_update_v1(const ebo_db *db, const char *sparql);
void ebo_db_free_v1(char *text);
void ebo_db_close_v1(ebo_db *db);
#ifdef __cplusplus
}
#endif
