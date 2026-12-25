#ifndef _DIRENT_H_
#define _DIRENT_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

#define MAXNAMLEN 255

#define DT_UNKNOWN 0
#define DT_FIFO 1
#define DT_CHR 2
#define DT_DIR 4
#define DT_REG 8
#define DT_LNK 10
#define DT_SOCK 12

typedef uint16_t reclen_t;

struct dirent {
	ino_t d_fileno;
	off_t d_off;
	uint16_t d_reclen;
	uint8_t d_type;
	uint8_t d_pad0;
	uint16_t d_namlen;
	uint16_t d_pad1;
	char d_name[MAXNAMLEN + 1];
};

#define d_ino d_fileno

typedef struct _dirdesc DIR;

#define _GENERIC_DIRSIZ(entry) (((__SIZE_TYPE__)&((struct dirent *)0)->d_name + (entry)->d_namlen + 8) & ~7ul)

struct posix_dent {
	ino_t d_ino;
	off_t __offset;
	reclen_t d_reclen;
	unsigned char d_type;
	unsigned char __zero;
	uint16_t d_namlen;
	uint16_t __spare;
	char d_name[];
};

ssize_t posix_getdents(int fd, void *entries, size_t room, int flags);
ssize_t getdents(int fd, char *entries, size_t room);
ssize_t getdirentries(int fd, char *entries, size_t room, off_t *base);
DIR *opendir(const char *path);
DIR *fdopendir(int fd);
int fdclosedir(DIR *dir);
struct dirent *readdir(DIR *dir);
void rewinddir(DIR *dir);
int dirfd(DIR *dir);
int closedir(DIR *dir);
long telldir(DIR *dir);
void seekdir(DIR *dir, long at);
int readdir_r(DIR *__restrict dir, struct dirent *__restrict entry, struct dirent **__restrict result);
int scandir(const char *path, struct dirent ***out, int (*keep)(const struct dirent *),
            int (*compare)(const struct dirent **, const struct dirent **));
int scandirat(int fd, const char *path, struct dirent ***out, int (*keep)(const struct dirent *),
              int (*compare)(const struct dirent **, const struct dirent **));
int versionsort(const struct dirent **a, const struct dirent **b);
int alphasort(const struct dirent **a, const struct dirent **b);

__END_DECLS

#endif
