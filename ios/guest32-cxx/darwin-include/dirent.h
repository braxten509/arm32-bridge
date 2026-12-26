#ifndef _GB_DIRENT_H
#define _GB_DIRENT_H
#include <sys/types.h>

/* Darwin's 64-bit inode entry, as the C table's readdir writes it. */
struct dirent {
    ino_t d_ino;
    __uint64_t d_seekoff;
    __uint16_t d_reclen;
    __uint16_t d_namlen;
    __uint8_t d_type;
    char d_name[1024];
};
typedef struct _dirdesc DIR;

#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_BLK 6
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12

__BEGIN_DECLS
DIR *opendir(const char *);
DIR *fdopendir(int);
struct dirent *readdir(DIR *);
int closedir(DIR *);
__END_DECLS
#endif
