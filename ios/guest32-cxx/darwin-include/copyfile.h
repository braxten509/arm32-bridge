#ifndef _GB_COPYFILE_H
#define _GB_COPYFILE_H
#include <sys/types.h>

typedef struct _copyfile_state *copyfile_state_t;
typedef __uint32_t copyfile_flags_t;

#define COPYFILE_DATA (1 << 3)

__BEGIN_DECLS
copyfile_state_t copyfile_state_alloc(void);
int copyfile_state_free(copyfile_state_t);
int fcopyfile(int, int, copyfile_state_t, copyfile_flags_t);
__END_DECLS
#endif
