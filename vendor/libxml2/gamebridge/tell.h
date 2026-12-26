/* Error messages go to functions of the game, which take the arguments after the format from the
 * stack, as Apple's rules say; Linux passes them in registers. gamebridge_tell writes the message
 * out first and then hands it over both ways, so that libxml2's own functions understand it too. */
#ifndef GAMEBRIDGE_TELL_H
#define GAMEBRIDGE_TELL_H
void gamebridge_tell(void (*listener)(void *, const char *, ...), void *context, const char *format, ...);
#endif
