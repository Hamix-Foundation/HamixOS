#ifndef _UUID_H_
#define _UUID_H_

#include <sys/uuid.h>

__BEGIN_DECLS

#define uuid_s_ok 0
#define uuid_s_bad_version 1
#define uuid_s_invalid_string_uuid 2
#define uuid_s_no_memory 3

int32_t uuid_compare(const uuid_t *a, const uuid_t *b, uint32_t *status);
void uuid_create(uuid_t *out, uint32_t *status);
void uuid_create_nil(uuid_t *out, uint32_t *status);
int32_t uuid_equal(const uuid_t *a, const uuid_t *b, uint32_t *status);
void uuid_from_string(const char *text, uuid_t *out, uint32_t *status);
uint16_t uuid_hash(const uuid_t *uuid, uint32_t *status);
int32_t uuid_is_nil(const uuid_t *uuid, uint32_t *status);
void uuid_to_string(const uuid_t *uuid, char **out, uint32_t *status);
void uuid_enc_le(void *out, const uuid_t *uuid);
void uuid_dec_le(const void *octets, uuid_t *out);
void uuid_enc_be(void *out, const uuid_t *uuid);
void uuid_dec_be(const void *octets, uuid_t *out);

__END_DECLS

#endif
