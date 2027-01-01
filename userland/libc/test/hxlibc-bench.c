#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <regex.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#define SMALL 24
#define LARGE (256 * 1024)
#define LIVE 1024
#define WORKERS 4
#define SORTED 100000

static volatile uintptr_t sink;
static char *source;
static char *target;
static void *live[LIVE];
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;

static uint64_t now(void)
{
	struct timespec t;
	clock_gettime(CLOCK_MONOTONIC, &t);
	return (uint64_t)t.tv_sec * 1000000000u + (uint64_t)t.tv_nsec;
}

static void measure(const char *name, void (*work)(size_t), size_t start)
{
	size_t rounds = start;
	uint64_t spent;
	for (;;) {
		uint64_t before = now();
		work(rounds);
		spent = now() - before;
		if (spent >= 50000000u || rounds >= (size_t)1 << 30)
			break;
		rounds *= 2;
	}
	printf("bench %-24s %12.1f ns\n", name, (double)spent / (double)rounds);
	fflush(stdout);
}

#define BYTES(p) __asm__ volatile("" : : "r"(p) : "memory")

static void copy_small(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		memcpy(target, source, SMALL);
		BYTES(target);
	}
}

static void copy_large(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		memcpy(target, source, LARGE);
		BYTES(target);
	}
}

static void fill_large(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		memset(target, 7, LARGE);
		BYTES(target);
	}
}

static void compare_large(size_t n)
{
	memcpy(target, source, LARGE);
	for (size_t i = 0; i < n; i++) {
		BYTES(target);
		sink += (uintptr_t)memcmp(target, source, LARGE);
	}
}

static void search_byte(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		BYTES(source);
		sink += (uintptr_t)memchr(source, 0, LARGE);
	}
}

static void length_small(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		BYTES(source);
		sink += strlen(source + LARGE - SMALL - 1);
	}
}

static void length_large(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		BYTES(source);
		sink += strlen(source);
	}
}

static void compare_text_large(size_t n)
{
	memcpy(target, source, LARGE);
	for (size_t i = 0; i < n; i++) {
		BYTES(target);
		sink += (uintptr_t)strcmp(target, source);
	}
}

static void search_text(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		BYTES(source);
		sink += (uintptr_t)strstr(source, "abcdefghijklmnopqrstuvwxyz0");
	}
}

static void allocate_one(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		void *p = malloc(64);
		BYTES(p);
		free(p);
	}
}

static void allocate_mixed(size_t n)
{
	uint32_t seed = 1;
	for (size_t i = 0; i < n; i++) {
		seed = seed * 1103515245u + 12345u;
		size_t slot = (seed >> 8) % LIVE;
		free(live[slot]);
		live[slot] = malloc(16 + (seed >> 16) % 4000);
		BYTES(live[slot]);
	}
}

static void *churn(void *argument)
{
	size_t rounds = (size_t)argument;
	void *held[64] = {0};
	for (size_t i = 0; i < rounds; i++) {
		free(held[i % 64]);
		held[i % 64] = malloc(32 + i % 512);
		BYTES(held[i % 64]);
	}
	for (size_t i = 0; i < 64; i++)
		free(held[i]);
	return NULL;
}

static void allocate_threads(size_t n)
{
	pthread_t threads[WORKERS];
	for (int i = 0; i < WORKERS; i++)
		pthread_create(&threads[i], NULL, churn, (void *)(n / WORKERS + 1));
	for (int i = 0; i < WORKERS; i++)
		pthread_join(threads[i], NULL);
}

static void start_thread(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		pthread_t thread;
		pthread_create(&thread, NULL, churn, (void *)0);
		pthread_join(thread, NULL);
	}
}

static void mutex_free(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		pthread_mutex_lock(&lock);
		sink++;
		pthread_mutex_unlock(&lock);
	}
}

static void *contend(void *argument)
{
	mutex_free((size_t)argument);
	return NULL;
}

static void mutex_busy(size_t n)
{
	pthread_t threads[WORKERS];
	for (int i = 0; i < WORKERS; i++)
		pthread_create(&threads[i], NULL, contend, (void *)(n / WORKERS + 1));
	for (int i = 0; i < WORKERS; i++)
		pthread_join(threads[i], NULL);
}

static void print_integers(size_t n)
{
	char out[128];
	for (size_t i = 0; i < n; i++) {
		snprintf(out, sizeof out, "%d %u %x %ld %s", (int)i, 42u, 0xbeefu, 123456789L, "text");
		BYTES(out);
	}
}

static void print_floats(size_t n)
{
	char out[128];
	for (size_t i = 0; i < n; i++) {
		snprintf(out, sizeof out, "%f %g %.17g", 3.25 + (double)i, 1e-7, 0.1);
		BYTES(out);
	}
}

static void parse_integers(size_t n)
{
	static const char text[] = "  -123456789";
	for (size_t i = 0; i < n; i++) {
		BYTES(text);
		sink += (uintptr_t)strtol(text, NULL, 10);
	}
}

static void parse_floats(size_t n)
{
	static const char text[] = "3.14159265358979e+10";
	for (size_t i = 0; i < n; i++) {
		BYTES(text);
		sink += (uintptr_t)strtod(text, NULL);
	}
}

static int by_value(const void *a, const void *b)
{
	uint32_t x = *(const uint32_t *)a;
	uint32_t y = *(const uint32_t *)b;
	return (x > y) - (x < y);
}

static void sort_numbers(size_t n)
{
	static uint32_t numbers[SORTED];
	for (size_t i = 0; i < n; i++) {
		uint32_t seed = 7;
		for (size_t j = 0; j < SORTED; j++) {
			seed = seed * 1103515245u + 12345u;
			numbers[j] = seed;
		}
		qsort(numbers, SORTED, sizeof *numbers, by_value);
		BYTES(numbers);
	}
}

static void write_bytes(size_t n)
{
	FILE *out = fopen("/dev/null", "w");
	if (!out)
		return;
	for (size_t i = 0; i < n; i++)
		fputc('a', out);
	fclose(out);
}

static void write_blocks(size_t n)
{
	FILE *out = fopen("/dev/null", "w");
	if (!out)
		return;
	for (size_t i = 0; i < n; i++)
		fwrite(source, 1, 100, out);
	fclose(out);
}

static void format_to_stream(size_t n)
{
	FILE *out = fopen("/dev/null", "w");
	if (!out)
		return;
	for (size_t i = 0; i < n; i++)
		fprintf(out, "line %zu: %s\n", i, "value");
	fclose(out);
}

static const char *file_name = "/tmp/hxlibc-bench.data";

static void read_bytes(size_t n)
{
	FILE *in = fopen(file_name, "r");
	if (!in)
		return;
	for (size_t i = 0; i < n; i++) {
		int c = getc(in);
		if (c == EOF)
			rewind(in);
		sink += (uintptr_t)c;
	}
	fclose(in);
}

static void open_and_read(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		FILE *in = fopen(file_name, "r");
		if (!in)
			return;
		sink += fread(target, 1, 4096, in);
		fclose(in);
	}
}

static void open_and_close(size_t n)
{
	for (size_t i = 0; i < n; i++) {
		int fd = open(file_name, O_RDONLY);
		if (fd < 0)
			return;
		close(fd);
	}
}

static void ask_about_file(size_t n)
{
	struct stat status;

	for (size_t i = 0; i < n; i++)
		sink += (uintptr_t)stat(file_name, &status);
}

static void read_page(size_t n)
{
	int fd = open(file_name, O_RDONLY);
	if (fd < 0)
		return;
	for (size_t i = 0; i < n; i++)
		sink += (uintptr_t)pread(fd, target, 4096, 0);
	close(fd);
}

static void system_write(size_t n)
{
	FILE *out = fopen("/dev/null", "w");
	if (!out)
		return;
	for (size_t i = 0; i < n; i++)
		sink += (uintptr_t)write(fileno(out), source, 1);
	fclose(out);
}

static void read_clock(size_t n)
{
	for (size_t i = 0; i < n; i++)
		sink += (uintptr_t)now();
}

static void sine(size_t n)
{
	double sum = 0;
	for (size_t i = 0; i < n; i++)
		sum += sin((double)i * 0.001);
	sink += (uintptr_t)(sum + 1000);
}

static void exponent(size_t n)
{
	double sum = 0;
	for (size_t i = 0; i < n; i++)
		sum += exp((double)(i % 1000) * 0.01);
	sink += (uintptr_t)sum;
}

static void power(size_t n)
{
	double sum = 0;
	for (size_t i = 0; i < n; i++)
		sum += pow(1.0001 + (double)(i % 100), 1.5);
	sink += (uintptr_t)sum;
}

static void match_expression(size_t n)
{
	regex_t expression;
	if (regcomp(&expression, "([a-z]+)@([a-z]+)\\.org", REG_EXTENDED))
		return;
	for (size_t i = 0; i < n; i++)
		sink += (uintptr_t)regexec(&expression, "write to someone@example.org today", 0, NULL, 0);
	regfree(&expression);
}

struct bench {
	const char *name;
	void (*work)(size_t);
	size_t start;
};

static const struct bench benches[] = {
	{"memcpy-24", copy_small, 1024},
	{"memcpy-256k", copy_large, 16},
	{"memset-256k", fill_large, 16},
	{"memcmp-256k", compare_large, 16},
	{"memchr-256k", search_byte, 16},
	{"strlen-24", length_small, 1024},
	{"strlen-256k", length_large, 16},
	{"strcmp-256k", compare_text_large, 16},
	{"strstr-256k", search_text, 4},
	{"malloc-64", allocate_one, 1024},
	{"malloc-mixed", allocate_mixed, 1024},
	{"malloc-4-threads", allocate_threads, 4096},
	{"pthread-create-join", start_thread, 16},
	{"mutex", mutex_free, 1024},
	{"mutex-4-threads", mutex_busy, 4096},
	{"snprintf-int", print_integers, 256},
	{"snprintf-float", print_floats, 256},
	{"strtol", parse_integers, 1024},
	{"strtod", parse_floats, 1024},
	{"qsort-100k", sort_numbers, 1},
	{"fputc", write_bytes, 4096},
	{"fwrite-100", write_blocks, 1024},
	{"fprintf", format_to_stream, 256},
	{"getc", read_bytes, 4096},
	{"fopen-fread-fclose", open_and_read, 64},
	{"open-close", open_and_close, 64},
	{"stat", ask_about_file, 64},
	{"pread-4k", read_page, 64},
	{"write-1", system_write, 256},
	{"clock_gettime", read_clock, 1024},
	{"sin", sine, 1024},
	{"exp", exponent, 1024},
	{"pow", power, 1024},
	{"regexec", match_expression, 64},
};

int main(int argc, char **argv)
{
	source = malloc(LARGE);
	target = malloc(LARGE);
	if (!source || !target)
		return 1;
	for (size_t i = 0; i + 1 < LARGE; i++)
		source[i] = (char)('a' + i % 23);
	source[LARGE - 1] = 0;
	FILE *data = fopen(file_name, "w");
	if (!data)
		return 1;
	fwrite(source, 1, 65536, data);
	fclose(data);
	for (size_t i = 0; i < sizeof benches / sizeof *benches; i++)
		if (argc < 2 || strstr(benches[i].name, argv[1]))
			measure(benches[i].name, benches[i].work, benches[i].start);
	unlink(file_name);
	puts("HXLIBC-BENCH: DONE");
	return 0;
}
