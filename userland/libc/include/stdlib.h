#ifndef _STDLIB_H_
#define _STDLIB_H_

#include <sys/cdefs.h>
#include <sys/_locale_t.h>
#include <alloca.h>
#include <stddef.h>
#include <stdint.h>

__BEGIN_DECLS

#define EXIT_SUCCESS 0
#define EXIT_FAILURE 1
#define RAND_MAX 0x7ffffffd
#define MB_CUR_MAX (__mb_cur_max())

size_t __mb_cur_max(void);

typedef struct {
    int quot;
    int rem;
} div_t;

typedef struct {
    long quot;
    long rem;
} ldiv_t;

typedef struct {
    long long quot;
    long long rem;
} lldiv_t;

void *malloc(size_t size);
void *calloc(size_t count, size_t size);
void *realloc(void *p, size_t size);
void *reallocarray(void *p, size_t count, size_t size);
void *aligned_alloc(size_t align, size_t size);
int posix_memalign(void **out, size_t align, size_t size);
void free(void *p);
void free_sized(void *p, size_t size);
void free_aligned_sized(void *p, size_t alignment, size_t size);
size_t malloc_usable_size(const void *p);

double strtod(const char *__restrict text, char **__restrict end);
float strtof(const char *__restrict text, char **__restrict end);
double atof(const char *text);
long strtol(const char *__restrict text, char **__restrict end, int base);
unsigned long strtoul(const char *__restrict text, char **__restrict end, int base);
long long strtoll(const char *__restrict text, char **__restrict end, int base);
unsigned long long strtoull(const char *__restrict text, char **__restrict end, int base);
int atoi(const char *text);
long atol(const char *text);
long long atoll(const char *text);
int abs(int n);
long labs(long n);
long long llabs(long long n);
div_t div(int a, int b);
ldiv_t ldiv(long a, long b);
lldiv_t lldiv(long long a, long long b);
int rand(void);
int rand_r(unsigned *seed);
void srand(unsigned seed);
void qsort(void *base, size_t count, size_t size, int (*compare)(const void *, const void *));
void qsort_r(void *base, size_t count, size_t size, int (*compare)(const void *, const void *, void *),
             void *argument);
void *bsearch(const void *key, const void *base, size_t count, size_t size,
              int (*compare)(const void *, const void *));
char *getenv(const char *name);
char *secure_getenv(const char *name);
char *realpath(const char *name, char *resolved);
uint32_t arc4random(void);
uint32_t arc4random_uniform(uint32_t bound);
void arc4random_buf(void *buf, size_t len);
int setenv(const char *name, const char *value, int overwrite);
int unsetenv(const char *name);
int putenv(char *string);
int clearenv(void);

int mblen(const char *text, size_t n);
int mbtowc(wchar_t *__restrict out, const char *__restrict text, size_t n);
int wctomb(char *out, wchar_t c);
size_t mbstowcs(wchar_t *__restrict out, const char *__restrict text, size_t limit);
size_t wcstombs(char *__restrict out, const wchar_t *__restrict text, size_t limit);

int system(const char *command);
int posix_openpt(int flags);
int grantpt(int fd);
int unlockpt(int fd);
char *ptsname(int fd);
int ptsname_r(int fd, char *out, size_t size);
int mkstemp(char *pattern);
int mkostemp(char *pattern, int flags);
int mkstemps(char *pattern, int suffix);
int mkostemps(char *pattern, int suffix, int flags);
int mkstempsat(int at, char *pattern, int suffix);
int mkostempsat(int at, char *pattern, int suffix, int flags);
char *mkdtempat(int at, char *pattern);
char *mkdtemp(char *pattern);

long random(void);
void srandom(unsigned seed);
char *initstate(unsigned seed, char *state, size_t size);
char *setstate(char *state);

struct random_data {
	uint32_t *words;
};

struct drand48_data {
	unsigned short x[3];
};

int random_r(struct random_data *data, int32_t *out);
int srandom_r(unsigned seed, struct random_data *data);
int initstate_r(unsigned seed, char *state, size_t size, struct random_data *data);
int setstate_r(char *state, struct random_data *data);
int srand48_r(long seed, struct drand48_data *state);
int drand48_r(struct drand48_data *state, double *out);
int lrand48_r(struct drand48_data *state, long *out);
int mrand48_r(struct drand48_data *state, long *out);
double drand48(void);
double erand48(unsigned short x[3]);
long lrand48(void);
long nrand48(unsigned short x[3]);
long mrand48(void);
long jrand48(unsigned short x[3]);
void srand48(long seed);
unsigned short *seed48(unsigned short seed[3]);
void lcong48(unsigned short parameters[7]);
extern const char *__progname;
const char *getprogname(void);
void setprogname(const char *name);

int atexit(void (*handler)(void));
int at_quick_exit(void (*handler)(void));
_Noreturn void quick_exit(int status);
_Noreturn void exit(int status);
_Noreturn void _Exit(int status);
_Noreturn void abort(void);

int getloadavg(double loadavg[], int count);

long double strtold(const char *__restrict text, char **__restrict end);
double strtod_l(const char *__restrict text, char **__restrict end, locale_t locale);
float strtof_l(const char *__restrict text, char **__restrict end, locale_t locale);
long double strtold_l(const char *__restrict text, char **__restrict end, locale_t locale);

void *reallocf(void *p, size_t size);
void *recallocarray(void *p, size_t old_count, size_t count, size_t size);
void freezero(void *p, size_t size);
void *memalign(size_t align, size_t size);
void *valloc(size_t size);
void *pvalloc(size_t size);
char *mkdtemps(char *path, int suffix);
int radixsort(const unsigned char **base, int count, const unsigned char *weights, unsigned end);
int sradixsort(const unsigned char **base, int count, const unsigned char *weights, unsigned end);
int mergesort(void *base, size_t count, size_t size, int (*compare)(const void *, const void *));
int heapsort(void *base, size_t count, size_t size, int (*compare)(const void *, const void *));
int getsubopt(char **options, char *const *names, char **value);
long a64l(const char *text);
char *l64a(long value);
long long strtonum(const char *text, long long least, long long greatest, const char **problem);
int rpmatch(const char *answer);

char *mktemp(char *path);

char *getbsize(int *header_length, long *block);

long strtol_l(const char *__restrict text, char **__restrict end, int base, locale_t locale);
long long strtoll_l(const char *__restrict text, char **__restrict end, int base, locale_t locale);
unsigned long strtoul_l(const char *__restrict text, char **__restrict end, int base, locale_t locale);
unsigned long long strtoull_l(const char *__restrict text, char **__restrict end, int base, locale_t locale);
int strfromd(char *__restrict out, size_t size, const char *__restrict format, double value);
int strfromf(char *__restrict out, size_t size, const char *__restrict format, float value);
int strfroml(char *__restrict out, size_t size, const char *__restrict format, long double value);
char *ecvt(double value, int count, int *__restrict point, int *__restrict sign);
char *fcvt(double value, int count, int *__restrict point, int *__restrict sign);
char *gcvt(double value, int count, char *out);

long long strtoq(const char *__restrict text, char **__restrict end, int base);
unsigned long long strtouq(const char *__restrict text, char **__restrict end, int base);
size_t memalignment(const void *address);
void srandomdev(void);
int reallocarr(void *place, size_t count, size_t size);

void *bsearch_s(const void *key, const void *base, size_t count, size_t size,
    int (*compare)(const void *, const void *, void *), void *argument);
int qsort_s(void *base, size_t count, size_t size, int (*compare)(const void *, const void *, void *), void *argument);

char *canonicalize_file_name(const char *path);

__END_DECLS

#endif
