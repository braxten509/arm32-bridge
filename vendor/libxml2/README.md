# libxml2 2.13.9

The XML library iPhones ship, from <https://download.gnome.org/sources/libxml2/2.13/> (MIT license,
`Copyright`). Only the parts games can reach are here: no schemas, catalogs, network or shell.

Ours: `config.h`, `include/libxml/xmlversion.h` (what is on), `gamebridge/` (the list of exports, and
`tell.c`), and one change in `error.c`: messages go to listeners through `gamebridge_tell`.
