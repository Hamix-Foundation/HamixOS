#ifndef _SEARCH_H_
#define _SEARCH_H_

#include <sys/cdefs.h>
#include <sys/types.h>

__BEGIN_DECLS

typedef struct entry {
	char *key;
	void *data;
} ENTRY;

typedef enum { FIND, ENTER } ACTION;
typedef enum { preorder, postorder, endorder, leaf } VISIT;

typedef struct __posix_tnode {
	void *key;
	struct __posix_tnode *children[2];
	int height;
} posix_tnode;

struct hsearch_data {
	ENTRY *__entries;
	size_t __capacity;
	size_t __filled;
};

int hcreate(size_t count);
void hdestroy(void);
ENTRY *hsearch(ENTRY item, ACTION action);
int hcreate_r(size_t count, struct hsearch_data *table);
void hdestroy_r(struct hsearch_data *table);
int hsearch_r(ENTRY item, ACTION action, ENTRY **found, struct hsearch_data *table);

void *tsearch(const void *key, void **root, int (*compare)(const void *, const void *));
void *tfind(const void *key, void *const *root, int (*compare)(const void *, const void *));
void *tdelete(const void *__restrict key, void **__restrict root, int (*compare)(const void *, const void *));
void twalk_r(const void *root, void (*visit)(const void *, VISIT, void *), void *context);
void twalk(const void *root, void (*visit)(const void *, VISIT, int));
void tdestroy(void *root, void (*release)(void *));

void *lfind(const void *key, const void *base, size_t *count, size_t width,
	    int (*compare)(const void *, const void *));
void *lsearch(const void *key, void *base, size_t *count, size_t width,
	      int (*compare)(const void *, const void *));
void insque(void *element, void *after);
void remque(void *element);

__END_DECLS

#endif
