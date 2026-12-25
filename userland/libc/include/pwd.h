#ifndef _PWD_H_
#define _PWD_H_

#include <sys/cdefs.h>
#include <stdio.h>
#include <sys/types.h>

#include <sys/_timespec.h>

__BEGIN_DECLS

struct passwd {
	char *pw_name;
	char *pw_passwd;
	uid_t pw_uid;
	gid_t pw_gid;
	time_t pw_change;
	char *pw_class;
	char *pw_gecos;
	char *pw_dir;
	char *pw_shell;
	time_t pw_expire;
	int pw_fields;
};

struct passwd *getpwnam(const char *name);
struct passwd *getpwuid(uid_t uid);
int getpwnam_r(const char *name, struct passwd *out, char *buf, size_t size, struct passwd **result);
int getpwuid_r(uid_t uid, struct passwd *out, char *buf, size_t size, struct passwd **result);
struct passwd *getpwent(void);
int getpwent_r(struct passwd *out, char *buffer, size_t size, struct passwd **result);
const char *user_from_uid(uid_t uid, int no_number);
int uid_from_user(const char *name, uid_t *uid);
void setpwent(void);
void endpwent(void);

struct passwd *fgetpwent(FILE *stream);
int putpwent(const struct passwd *user, FILE *stream);

__END_DECLS

#endif
