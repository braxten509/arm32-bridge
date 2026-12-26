# Local changes to rquickjs-sys 0.15.0

Copied from crates.io without the test, example, documentation and WebAssembly files:

1. `quickjs/libregexp.c` and `quickjs/libregexp-opcode.h`: capture group numbers take two bytes in
   a compiled pattern instead of one, and `CAPTURE_COUNT_MAX` is 32767 instead of 255. Apple's
   JavaScriptCore has no such low limit, and Shadow Fight 4's scripts use a pattern with more
   than 255 groups ("SyntaxError: too many captures").
