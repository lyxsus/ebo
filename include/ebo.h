#pragma once
#ifdef __cplusplus
extern "C" {
#endif
/* Borrowed NUL-terminated UTF-8 inputs. Free the owned JSON result once. */
char *ebo_call_v1(const char *source, const char *entry, const char *json_args);
void ebo_free_v1(char *response);
#ifdef __cplusplus
}
#endif
