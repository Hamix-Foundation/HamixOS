#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

enum { OBJECTS_MAX = 512, WORDS_MAX = 1024, REQUESTS_MAX = 14, GLOBALS = 11, POOL_BYTES = 256 * 1024 };
enum { CONNECT_TRIES = 50, CONNECT_PAUSE_US = 100000, SILENCE_MS = 20000, LIFE_MAX = 2000, STRING_MAX = 200 };

struct request {
	const char *arguments;
	bool destroys;
};

struct interface {
	char kind;
	const char *name;
	uint32_t version;
	struct request requests[REQUESTS_MAX];
};

#define ASK(arguments) {arguments, false}
#define GONE {"", true}

static const struct interface interfaces[] = {
	{'D', NULL, 0, {ASK("nc"), ASK("nr")}},
	{'C', "wl_compositor", 4, {ASK("ns"), ASK("ng")}},
	{'H', "wl_shm", 1, {ASK("npfy")}},
	{'E', "wl_seat", 5, {ASK("nP"), ASK("nK"), {NULL, false}, GONE}},
	{'O', "wl_output", 2, {GONE}},
	{'W', "xdg_wm_base", 3, {GONE, ASK("nq"), ASK("nxos"), ASK("u")}},
	{'B', "wl_subcompositor", 1, {GONE, ASK("nbosos")}},
	{'M', "wl_data_device_manager", 3, {ASK("nS"), ASK("nVoE")}},
	{'L', "zxdg_decoration_manager_v1", 1, {GONE, ASK("nloX")}},
	{'U', "wp_cursor_shape_manager_v1", 1, {GONE, ASK("nvoP")}},
	{'R', "zwp_relative_pointer_manager_v1", 1, {GONE, ASK("ntoP")}},
	{'N', "zwp_pointer_constraints_v1", 1, {GONE, ASK("nkosoPog1"), ASK("njosoPog1")}},
	{'g', NULL, 0, {GONE, ASK("iiii"), ASK("iiii")}},
	{'s',
	 NULL,
	 0,
	 {GONE, ASK("oBii"), ASK("iiii"), ASK("nc"), ASK("og"), ASK("og"), ASK(""), ASK("i"), ASK("1"), ASK("iiii")}},
	{'p', NULL, 0, {ASK("nBzzzzu"), GONE, ASK("y")}},
	{'P', NULL, 0, {ASK("uosii"), GONE}},
	{'K', NULL, 0, {GONE}},
	{'q', NULL, 0, {GONE, ASK("zz"), ASK("iizz"), ASK("u"), ASK("u"), ASK("u"), ASK("ii"), ASK(""), ASK("zz"), ASK("e")}},
	{'x', NULL, 0, {GONE, ASK("nX"), ASK("nYoxoq"), ASK("iizz"), ASK("e")}},
	{'X',
	 NULL,
	 0,
	 {GONE,
	 ASK("oX"),
	 ASK("a"),
	 ASK("a"),
	 ASK("oEeii"),
	 ASK("oEe"),
	 ASK("oEeu"),
	 ASK("zz"),
	 ASK("zz"),
	 ASK(""),
	 ASK(""),
	 ASK("oO"),
	 ASK(""),
	 ASK("")}},
	{'Y', NULL, 0, {GONE, ASK("oEe"), ASK("oqu")}},
	{'b', NULL, 0, {GONE, ASK("ii"), ASK("os"), ASK("os"), ASK(""), ASK("")}},
	{'S', NULL, 0, {ASK("a"), GONE, ASK("u")}},
	{'V', NULL, 0, {ASK("oSosose"), ASK("oSe"), GONE}},
	{'l', NULL, 0, {GONE, ASK("u"), ASK("")}},
	{'v', NULL, 0, {GONE, ASK("em")}},
	{'t', NULL, 0, {GONE}},
	{'k', NULL, 0, {GONE, ASK("ii"), ASK("og")}},
	{'j', NULL, 0, {GONE, ASK("og")}},
};

enum { INTERFACES = sizeof(interfaces) / sizeof(*interfaces) };

struct object {
	uint32_t id;
	const struct interface *interface;
};

static const char OPTIONAL_KINDS[] = "gOS";

static uint64_t random_state;
static struct object objects[OBJECTS_MAX];
static size_t object_count;
static uint32_t next_id, last_serial;
static int sock = -1, pool_file = -1;
static unsigned long sent, lives;

static uint64_t random_word(void)
{
	random_state ^= random_state << 13;
	random_state ^= random_state >> 7;
	random_state ^= random_state << 17;
	return random_state;
}

static uint32_t below(uint32_t bound)
{
	return (uint32_t)(random_word() >> 20) % bound;
}

static const struct interface *interface_of(char kind)
{
	for (size_t i = 0; i < INTERFACES; i++)
		if (interfaces[i].kind == kind)
			return &interfaces[i];
	return NULL;
}

static void remember(uint32_t id, char kind)
{
	const struct interface *interface = interface_of(kind);

	if (interface && object_count < OBJECTS_MAX)
		objects[object_count++] = (struct object){id, interface};
}

static uint32_t object_of(char kind)
{
	uint32_t chosen = 0, seen = 0;

	if (below(64) == 0)
		return object_count ? objects[below((uint32_t)object_count)].id : 0;
	for (size_t i = 0; i < object_count; i++)
		if (objects[i].interface->kind == kind && below(++seen) == 0)
			chosen = objects[i].id;
	return chosen;
}

static uint32_t any_number(void)
{
	static const uint32_t edges[] = {0, 1, 2, 0x7fffffff, 0x80000000, 0xffffffff, 0x10000, 0xffff, 0x7fffff00, 0xff000000};

	switch (below(4)) {
	case 0:
		return edges[below(sizeof(edges) / sizeof(*edges))];
	case 1:
		return (uint32_t)random_word();
	default:
		return below(400);
	}
}

static uint32_t likely_size(void)
{
	return below(12) == 0 ? any_number() : 1 + below(200);
}

static size_t put_text(uint32_t *out)
{
	size_t length = 1 + below(STRING_MAX), words = (length + 3) / 4;

	out[0] = (uint32_t)length;
	out[words] = 0;
	for (size_t i = 0; i < length; i++)
		((char *)&out[1])[i] = (char)(below(20) ? 'a' + below(26) : below(256));
	if (below(16))
		((char *)&out[1])[length - 1] = 0;
	return words + 1;
}

static int transmit(uint32_t *words, size_t count, int fd)
{
	char control[CMSG_SPACE(sizeof(int))] = {0};
	struct iovec part = {.iov_base = words, .iov_len = count * 4};
	struct msghdr message = {.msg_iov = &part, .msg_iovlen = 1};

	if (fd >= 0) {
		message.msg_control = control;
		message.msg_controllen = sizeof(control);
		struct cmsghdr *header = CMSG_FIRSTHDR(&message);
		header->cmsg_len = CMSG_LEN(sizeof(int));
		header->cmsg_level = SOL_SOCKET;
		header->cmsg_type = SCM_RIGHTS;
		memcpy(CMSG_DATA(header), &fd, sizeof(int));
	}
	return sendmsg(sock, &message, MSG_NOSIGNAL) == (ssize_t)(count * 4) ? 0 : -1;
}

static int request_from(size_t index)
{
	static uint32_t words[WORDS_MAX];
	const struct object target = objects[index];
	uint32_t opcode = below(REQUESTS_MAX), created = 0;
	size_t used = 2;
	int fd = -1;
	char created_kind = 0;

	while (opcode && !target.interface->requests[opcode].arguments)
		opcode = below(opcode);
	const struct request *request = &target.interface->requests[opcode];
	if (request->destroys && below(4))
		return 0;
	if (object_count > OBJECTS_MAX / 2 && !request->destroys && request->arguments[0] == 'n')
		return 0;
	for (const char *at = request->arguments; *at; at++) {
		switch (*at) {
		case 'n':
			created = next_id++;
			created_kind = *++at;
			words[used++] = created;
			break;
		case 'o':
			words[used] = object_of(*++at);
			if (!words[used++] && !strchr(OPTIONAL_KINDS, *at) && below(64)) {
				next_id -= created != 0;
				return 0;
			}
			break;
		case 'a':
			used += put_text(&words[used]);
			break;
		case 'f':
			fd = below(16) ? pool_file : 0;
			break;
		case 'e':
			words[used++] = below(8) ? last_serial : any_number();
			break;
		case 'z':
			words[used++] = likely_size();
			break;
		case 'y':
			words[used++] = below(64) ? POOL_BYTES : any_number();
			break;
		case '1':
			words[used++] = below(64) ? 1 : any_number();
			break;
		case 'm':
			words[used++] = below(64) ? 1 + below(32) : any_number();
			break;
		default:
			words[used++] = any_number();
		}
	}
	if (target.interface->kind == 'p' && opcode == 0 && below(8)) {
		words[3] = below(1024) * 4;
		words[6] = words[4] * 4;
		words[7] = below(2);
	}
	words[0] = target.id;
	words[1] = (uint32_t)(used * 4) << 16 | opcode;
	if (below(2000) == 0)
		words[1] = (uint32_t)random_word();
	if (request->destroys)
		objects[index] = objects[--object_count];
	if (created_kind)
		remember(created, created_kind);
	sent++;
	return transmit(words, used, fd);
}

static int greet(void)
{
	static uint32_t words[WORDS_MAX];

	object_count = 0;
	next_id = 2;
	remember(1, 'D');
	words[0] = 1;
	words[1] = 12u << 16 | 1;
	words[2] = next_id++;
	if (transmit(words, 3, -1))
		return -1;
	for (uint32_t i = 1; i <= GLOBALS; i++) {
		const struct interface *interface = &interfaces[i];
		size_t length = strlen(interface->name) + 1, text = (length + 3) / 4, used = 4 + text;
		memset(words, 0, sizeof(words));
		words[2] = i;
		words[3] = (uint32_t)length;
		memcpy(&words[4], interface->name, length);
		words[used++] = interface->version;
		words[used++] = next_id;
		words[0] = 2;
		words[1] = (uint32_t)(used * 4) << 16;
		if (transmit(words, used, -1))
			return -1;
		remember(next_id++, interface->kind);
	}
	return 0;
}

static int join(void)
{
	struct sockaddr_un address = {.sun_family = AF_UNIX};
	const char *directory = getenv("XDG_RUNTIME_DIR"), *name = getenv("WAYLAND_DISPLAY");

	snprintf(address.sun_path, sizeof(address.sun_path), "%s/%s", directory ? directory : "/tmp", name ? name : "wayland-0");
	for (int i = 0; i < CONNECT_TRIES; i++) {
		sock = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
		if (sock >= 0 && connect(sock, (struct sockaddr *)&address, sizeof(address)) == 0)
			return 0;
		close(sock);
		usleep(CONNECT_PAUSE_US);
	}
	return -1;
}

static int listen_to_events(int patience)
{
	static uint32_t words[2048];
	struct pollfd one = {.fd = sock, .events = POLLIN};

	while (poll(&one, 1, patience) > 0) {
		ssize_t got = recv(sock, words, sizeof(words), MSG_DONTWAIT);
		if (got <= 0)
			return -1;
		for (size_t at = 0; at + 2 < (size_t)got / 4;) {
			size_t size = words[at + 1] >> 16;
			for (size_t i = 0; i < object_count; i++)
				if (objects[i].id == words[at] && objects[i].interface->kind == 'x')
					last_serial = words[at + 2];
			if (size < 8)
				break;
			at += size / 4;
		}
		patience = 0;
	}
	return 0;
}

static int answers(void)
{
	uint32_t words[3] = {1, 12u << 16, next_id++}, reply[1024];
	struct pollfd one = {.fd = sock, .events = POLLIN};

	if (transmit(words, 3, -1))
		return -1;
	return poll(&one, 1, SILENCE_MS) > 0 && recv(sock, reply, sizeof(reply), 0) > 0 ? 0 : -1;
}

int main(int argc, char **argv)
{
	unsigned long seed = argc > 1 ? strtoul(argv[1], NULL, 10) : 1, rounds = argc > 2 ? strtoul(argv[2], NULL, 10) : 20000;

	random_state = seed * 0x9e3779b97f4a7c15u + 1;
	pool_file = memfd_create("storm", MFD_CLOEXEC);
	if (pool_file < 0 || ftruncate(pool_file, POOL_BYTES)) {
		printf("hxwayland-storm: no memory to share: %s\n", strerror(errno));
		return 1;
	}
	while (sent < rounds) {
		if (join()) {
			printf("hxwayland-storm: nobody listens after %lu requests: %s\n", sent, strerror(errno));
			return 1;
		}
		lives++;
		if (greet() == 0)
			for (unsigned long end = sent + LIFE_MAX; sent < end && object_count;)
				if (request_from(below((uint32_t)object_count)) || (below(8) == 0 && listen_to_events(below(64) ? 0 : 20)))
					break;
		close(sock);
	}
	if (join() || greet() || answers()) {
		printf("hxwayland-storm: no answer after %lu requests\n", sent);
		return 1;
	}
	printf("hxwayland-storm: calmed after %lu requests in %lu lives\n", sent, lives);
	return 0;
}
