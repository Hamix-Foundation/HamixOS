#ifndef _GRP_H_
#define _GRP_H_

#include <sys/cdefs.h>
#include <stdio.h>
#include <sys/types.h>

__BEGIN_DECLS

struct group {
	char *gr_name;
	char *gr_passwd;
	gid_t gr_gid;
	char **gr_mem;
};

struct group *getgrnam(const char *name);
struct group *getgrgid(gid_t gid);
int getgrnam_r(const char *name, struct group *out, char *buf, size_t size, struct group **result);
int getgrgid_r(gid_t gid, struct group *out, char *buf, size_t size, struct group **result);
struct group *getgrent(void);
int getgrent_r(struct group *out, char *buffer, size_t size, struct group **result);
const char *group_from_gid(gid_t gid, int no_number);
int gid_from_group(const char *name, gid_t *gid);
void setgrent(void);
void endgrent(void);

struct group *fgetgrent(FILE *stream);
int putgrent(const struct group *group, FILE *stream);

__END_DECLS

#endif
