#ifndef _TIME_H_
#define _TIME_H_

#include <sys/cdefs.h>
#include <sys/_locale_t.h>
#include <stddef.h>
#include <sys/_timespec.h>

__BEGIN_DECLS

typedef int clockid_t;
typedef long clock_t;
typedef int pid_t;

#define CLOCKS_PER_SEC 1000000
#define CLOCK_THREAD_CPUTIME_ID 14
#define CLOCK_PROCESS_CPUTIME_ID 15

#define CLOCK_REALTIME 0
#define CLOCK_MONOTONIC 4
#define CLOCK_UPTIME 5
#define CLOCK_BOOTTIME CLOCK_UPTIME
#define CLOCK_UPTIME_PRECISE 7
#define CLOCK_UPTIME_FAST 8
#define CLOCK_REALTIME_PRECISE 9
#define CLOCK_REALTIME_FAST 10
#define CLOCK_MONOTONIC_PRECISE 11
#define CLOCK_MONOTONIC_FAST 12
#define CLOCK_SECOND 13

#define TIMER_ABSTIME 1
#define TIME_UTC 1

struct tm {
	int tm_sec;
	int tm_min;
	int tm_hour;
	int tm_mday;
	int tm_mon;
	int tm_year;
	int tm_wday;
	int tm_yday;
	int tm_isdst;
	long tm_gmtoff;
	const char *tm_zone;
};

extern char *tzname[2];
extern long timezone;
extern int daylight;

void tzset(void);
clock_t clock(void);
int clock_getcpuclockid(pid_t pid, clockid_t *out);
char *strptime_l(const char *__restrict text, const char *__restrict format, struct tm *__restrict tm, locale_t locale);
char *strptime(const char *__restrict text, const char *__restrict format, struct tm *__restrict tm);
time_t time(time_t *out);
double difftime(time_t end, time_t start);
time_t mktime(struct tm *tm);
time_t timelocal(struct tm *tm);
int timespec_getres(struct timespec *out, int base);
time_t timegm(struct tm *tm);
struct tm *gmtime(const time_t *time);
struct tm *gmtime_r(const time_t *time, struct tm *out);
struct tm *localtime(const time_t *time);
struct tm *localtime_r(const time_t *time, struct tm *out);
char *asctime(const struct tm *tm);
char *asctime_r(const struct tm *tm, char *out);
char *ctime(const time_t *time);
char *ctime_r(const time_t *time, char *out);
size_t strftime(char *__restrict out, size_t size, const char *__restrict format, const struct tm *__restrict tm);
int timespec_get(struct timespec *out, int base);
int clock_gettime(clockid_t id, struct timespec *out);
int clock_getres(clockid_t id, struct timespec *out);
int clock_settime(clockid_t id, const struct timespec *time);
int clock_nanosleep(clockid_t id, int flags, const struct timespec *request, struct timespec *remain);
int nanosleep(const struct timespec *request, struct timespec *remain);

typedef struct __timer *timer_t;

struct itimerspec {
	struct timespec it_interval;
	struct timespec it_value;
};

struct sigevent;

int timer_create(clockid_t id, struct sigevent *__restrict event, timer_t *__restrict out);
int timer_delete(timer_t timer);
int timer_settime(timer_t timer, int flags, const struct itimerspec *__restrict value, struct itimerspec *__restrict old);
int timer_gettime(timer_t timer, struct itimerspec *value);
int timer_getoverrun(timer_t timer);

size_t strftime_l(char *__restrict out, size_t size, const char *__restrict format, const struct tm *__restrict tm, locale_t locale);

extern int getdate_err;
struct tm *getdate(const char *text);
int getdate_r(const char *__restrict text, struct tm *__restrict out);

__END_DECLS

#endif
