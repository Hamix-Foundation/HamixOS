#ifndef _HXWLAN_H
#define _HXWLAN_H

#include <stddef.h>
#include <stdint.h>
#include <sys/cdefs.h>

#define HXWLAN_NAME_BYTES 32
#define HXWLAN_MASTER_BYTES 32

#define HXWLAN_OPEN 0
#define HXWLAN_UNSUPPORTED 1
#define HXWLAN_WPA2 2
#define HXWLAN_WPA3 3

#define HXWLAN_IDLE 0
#define HXWLAN_SCANNING 1
#define HXWLAN_JOINING 2
#define HXWLAN_CONNECTED 3

struct hxwlan_network {
	uint8_t name[HXWLAN_NAME_BYTES];
	uint8_t name_length;
	uint8_t quality;
	uint8_t security;
	uint8_t channel;
	uint8_t connected;
};

struct hxwlan_state {
	uint8_t name[HXWLAN_NAME_BYTES];
	uint8_t name_length;
	uint8_t state;
	uint8_t failure;
};

struct hxwlan_known {
	uint8_t name[HXWLAN_NAME_BYTES];
	uint8_t name_length;
	uint8_t secured;
	uint8_t master[HXWLAN_MASTER_BYTES];
};

__BEGIN_DECLS
int hxwlan_scan(void);
int hxwlan_network(unsigned position, struct hxwlan_network *out);
int hxwlan_state(struct hxwlan_state *out);
int hxwlan_join(const void *name, size_t name_length, const char *passphrase);
int hxwlan_leave(void);
int hxwlan_known(unsigned position, struct hxwlan_known *out);
int hxwlan_remember(const struct hxwlan_known *network);
int hxwlan_forget(const void *name, size_t name_length);
int hxwlan_wait(void);
__END_DECLS

#endif
