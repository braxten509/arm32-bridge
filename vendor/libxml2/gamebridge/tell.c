/* See tell.h. */
#include <stdarg.h>
#include <stdio.h>
#include "tell.h"

#define LONGEST 4096

/* The ninth argument is the first one on the stack. */
typedef void (*both_ways)(void *, const char *, const char *, long, long, long, long, long, const char *);

void gamebridge_tell(void (*listener)(void *, const char *, ...), void *context, const char *format, ...) {
    char text[LONGEST];
    va_list arguments;
    if (listener == NULL)
        return;
    va_start(arguments, format);
    vsnprintf(text, sizeof text, format, arguments);
    va_end(arguments);
    ((both_ways)listener)(context, "%s", text, 0, 0, 0, 0, 0, text);
}
