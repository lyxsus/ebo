#include "ebo.h"
#include <stdio.h>
#include <string.h>

int main(void) {
    char *reply = ebo_call_v1("pub double(n) = n * 2.", "double", "[21]");
    puts(reply);
    int failed = strcmp(reply, "{\"ok\":42}") != 0;
    ebo_free_v1(reply);
    return failed;
}
