#ifndef _UTMPX_H_
#define _UTMPX_H_

#include <sys/cdefs.h>
#include <sys/time.h>
#include <sys/types.h>

__BEGIN_DECLS

#define EMPTY 0
#define BOOT_TIME 1
#define OLD_TIME 2
#define NEW_TIME 3
#define USER_PROCESS 4
#define INIT_PROCESS 5
#define LOGIN_PROCESS 6
#define DEAD_PROCESS 7
#define SHUTDOWN_TIME 8

#define UTXDB_ACTIVE 0
#define UTXDB_LASTLOGIN 1
#define UTXDB_LOG 2

struct utmpx {
	short ut_type;
	struct timeval ut_tv;
	char ut_id[8];
	pid_t ut_pid;
	char ut_user[32];
	char ut_line[16];
	char ut_host[128];
};

void setutxent(void);
void endutxent(void);
int setutxdb(int database, const char *path);
struct utmpx *getutxent(void);
struct utmpx *getutxid(const struct utmpx *wanted);
struct utmpx *getutxline(const struct utmpx *wanted);
struct utmpx *pututxline(const struct utmpx *record);

__END_DECLS

#endif
