#ifndef _SYS_TREE_H_
#define _SYS_TREE_H_

#include <sys/cdefs.h>
#include <stddef.h>

struct __attribute__((__may_alias__)) __hx_links {
	void *side[2];
	void *parent;
	int red;
};

#define __HX_TREE_HELPER static inline __attribute__((__unused__))

__HX_TREE_HELPER struct __hx_links *__hx_links_of(void *node, size_t at)
{
	return (struct __hx_links *)((char *)node + at);
}

__HX_TREE_HELPER int __hx_is_red(void *node, size_t at)
{
	return node != NULL && __hx_links_of(node, at)->red;
}

__HX_TREE_HELPER void __hx_replace_child(void **root, void *parent, void *from, void *to, size_t at)
{
	if (parent == NULL)
		*root = to;
	else
		__hx_links_of(parent, at)->side[__hx_links_of(parent, at)->side[1] == from] = to;
}

__HX_TREE_HELPER void __hx_rotate(void **root, void *top, int side, size_t at)
{
	struct __hx_links *upper = __hx_links_of(top, at);
	void *riser = upper->side[!side];
	struct __hx_links *lower = __hx_links_of(riser, at);

	upper->side[!side] = lower->side[side];
	if (lower->side[side] != NULL)
		__hx_links_of(lower->side[side], at)->parent = top;
	lower->parent = upper->parent;
	__hx_replace_child(root, upper->parent, top, riser, at);
	lower->side[side] = top;
	upper->parent = riser;
}

__HX_TREE_HELPER void __hx_tree_added(void **root, void *node, size_t at)
{
	while (__hx_is_red(__hx_links_of(node, at)->parent, at)) {
		void *parent = __hx_links_of(node, at)->parent;
		void *grand = __hx_links_of(parent, at)->parent;
		int side = __hx_links_of(grand, at)->side[1] == parent;
		void *uncle = __hx_links_of(grand, at)->side[!side];

		if (__hx_is_red(uncle, at)) {
			__hx_links_of(parent, at)->red = 0;
			__hx_links_of(uncle, at)->red = 0;
			__hx_links_of(grand, at)->red = 1;
			node = grand;
			continue;
		}
		if (__hx_links_of(parent, at)->side[!side] == node) {
			__hx_rotate(root, parent, side, at);
			parent = node;
		}
		__hx_links_of(parent, at)->red = 0;
		__hx_links_of(grand, at)->red = 1;
		__hx_rotate(root, grand, !side, at);
		break;
	}
	__hx_links_of(*root, at)->red = 0;
}

__HX_TREE_HELPER void __hx_tree_shortened(void **root, void *parent, void *node, size_t at)
{
	while (node != *root && !__hx_is_red(node, at)) {
		int side = __hx_links_of(parent, at)->side[1] == node;
		void *other = __hx_links_of(parent, at)->side[!side];
		struct __hx_links *links;

		if (__hx_is_red(other, at)) {
			__hx_links_of(other, at)->red = 0;
			__hx_links_of(parent, at)->red = 1;
			__hx_rotate(root, parent, side, at);
			other = __hx_links_of(parent, at)->side[!side];
		}
		links = __hx_links_of(other, at);
		if (!__hx_is_red(links->side[0], at) && !__hx_is_red(links->side[1], at)) {
			links->red = 1;
			node = parent;
			parent = __hx_links_of(node, at)->parent;
			continue;
		}
		if (!__hx_is_red(links->side[!side], at)) {
			__hx_links_of(links->side[side], at)->red = 0;
			links->red = 1;
			__hx_rotate(root, other, !side, at);
			other = __hx_links_of(parent, at)->side[!side];
			links = __hx_links_of(other, at);
		}
		links->red = __hx_links_of(parent, at)->red;
		__hx_links_of(parent, at)->red = 0;
		__hx_links_of(links->side[!side], at)->red = 0;
		__hx_rotate(root, parent, side, at);
		node = *root;
	}
	if (node != NULL)
		__hx_links_of(node, at)->red = 0;
}

__HX_TREE_HELPER void *__hx_tree_end(void *node, int side, size_t at)
{
	while (node != NULL && __hx_links_of(node, at)->side[side] != NULL)
		node = __hx_links_of(node, at)->side[side];
	return node;
}

__HX_TREE_HELPER void *__hx_tree_step(void *node, int side, size_t at)
{
	struct __hx_links *links = __hx_links_of(node, at);

	if (links->side[side] != NULL)
		return __hx_tree_end(links->side[side], !side, at);
	while (links->parent != NULL && __hx_links_of(links->parent, at)->side[side] == node) {
		node = links->parent;
		links = __hx_links_of(node, at);
	}
	return links->parent;
}

__HX_TREE_HELPER void *__hx_tree_remove(void **root, void *node, size_t at)
{
	struct __hx_links *links = __hx_links_of(node, at);
	void *child, *parent;
	int red = links->red;

	if (links->side[0] == NULL || links->side[1] == NULL) {
		child = links->side[links->side[0] == NULL];
		parent = links->parent;
		if (child != NULL)
			__hx_links_of(child, at)->parent = parent;
		__hx_replace_child(root, parent, node, child, at);
	} else {
		void *next = __hx_tree_end(links->side[1], 0, at);
		struct __hx_links *taken = __hx_links_of(next, at);

		red = taken->red;
		child = taken->side[1];
		parent = taken->parent;
		if (parent == node) {
			parent = next;
		} else {
			__hx_links_of(parent, at)->side[0] = child;
			if (child != NULL)
				__hx_links_of(child, at)->parent = parent;
			taken->side[1] = links->side[1];
			__hx_links_of(links->side[1], at)->parent = next;
		}
		taken->side[0] = links->side[0];
		__hx_links_of(links->side[0], at)->parent = next;
		taken->parent = links->parent;
		taken->red = links->red;
		__hx_replace_child(root, links->parent, node, next, at);
	}
	if (!red)
		__hx_tree_shortened(root, parent, child, at);
	return node;
}

__HX_TREE_HELPER void __hx_tree_attach(void **root, void *parent, int side, void *node, size_t at)
{
	struct __hx_links *links = __hx_links_of(node, at);

	links->side[0] = links->side[1] = NULL;
	links->parent = parent;
	links->red = 1;
	if (parent == NULL)
		*root = node;
	else
		__hx_links_of(parent, at)->side[side] = node;
	__hx_tree_added(root, node, at);
}

#define RB_HEAD(name, type) \
	struct name { \
		struct type *rbh_root; \
	}
#define RB_INITIALIZER(head) {NULL}
#define RB_INIT(head) ((void)((head)->rbh_root = NULL))
#define RB_ENTRY(type) \
	struct { \
		struct type *rbe_link[2]; \
		struct type *rbe_parent; \
		int rbe_color; \
	}
#define RB_LEFT(node, field) (node)->field.rbe_link[0]
#define RB_RIGHT(node, field) (node)->field.rbe_link[1]
#define RB_PARENT(node, field) (node)->field.rbe_parent
#define RB_COLOR(node, field) (node)->field.rbe_color
#define RB_ROOT(head) (head)->rbh_root
#define RB_EMPTY(head) (RB_ROOT(head) == NULL)

#define RB_NEGINF -1
#define RB_INF 1

#define __HX_TREE_DECLARE(name, type, storage) \
	storage struct type *name##_RB_INSERT(struct name *, struct type *); \
	storage struct type *name##_RB_REMOVE(struct name *, struct type *); \
	storage struct type *name##_RB_FIND(struct name *, struct type *); \
	storage struct type *name##_RB_NFIND(struct name *, struct type *); \
	storage struct type *name##_RB_NEXT(struct type *); \
	storage struct type *name##_RB_PREV(struct type *); \
	storage struct type *name##_RB_MINMAX(struct name *, int);

#define __HX_TREE_DEFINE(name, type, field, compare, storage) \
	storage struct type *name##_RB_INSERT(struct name *head, struct type *added) \
	{ \
		struct type *at = head->rbh_root, *parent = NULL; \
		int order = 0; \
		while (at != NULL) { \
			parent = at; \
			order = (compare)(added, at); \
			if (order == 0) \
				return at; \
			at = at->field.rbe_link[order > 0]; \
		} \
		__hx_tree_attach((void **)&head->rbh_root, parent, order > 0, added, offsetof(struct type, field)); \
		return NULL; \
	} \
	storage struct type *name##_RB_REMOVE(struct name *head, struct type *node) \
	{ \
		return (struct type *)__hx_tree_remove((void **)&head->rbh_root, node, offsetof(struct type, field)); \
	} \
	storage struct type *name##_RB_FIND(struct name *head, struct type *wanted) \
	{ \
		struct type *at = head->rbh_root; \
		while (at != NULL) { \
			int order = (compare)(wanted, at); \
			if (order == 0) \
				break; \
			at = at->field.rbe_link[order > 0]; \
		} \
		return at; \
	} \
	storage struct type *name##_RB_NFIND(struct name *head, struct type *wanted) \
	{ \
		struct type *at = head->rbh_root, *best = NULL; \
		while (at != NULL) { \
			int order = (compare)(wanted, at); \
			if (order == 0) \
				return at; \
			if (order < 0) \
				best = at; \
			at = at->field.rbe_link[order > 0]; \
		} \
		return best; \
	} \
	storage struct type *name##_RB_NEXT(struct type *node) \
	{ \
		return (struct type *)__hx_tree_step(node, 1, offsetof(struct type, field)); \
	} \
	storage struct type *name##_RB_PREV(struct type *node) \
	{ \
		return (struct type *)__hx_tree_step(node, 0, offsetof(struct type, field)); \
	} \
	storage struct type *name##_RB_MINMAX(struct name *head, int way) \
	{ \
		return (struct type *)__hx_tree_end(head->rbh_root, way > 0, offsetof(struct type, field)); \
	}

#define RB_PROTOTYPE(name, type, field, compare) __HX_TREE_DECLARE(name, type, )
#define RB_PROTOTYPE_STATIC(name, type, field, compare) \
	__HX_TREE_DECLARE(name, type, static __attribute__((__unused__)))
#define RB_GENERATE(name, type, field, compare) __HX_TREE_DEFINE(name, type, field, compare, )
#define RB_GENERATE_STATIC(name, type, field, compare) \
	__HX_TREE_DEFINE(name, type, field, compare, static __attribute__((__unused__)))

#define RB_INSERT(name, head, node) name##_RB_INSERT(head, node)
#define RB_REMOVE(name, head, node) name##_RB_REMOVE(head, node)
#define RB_FIND(name, head, wanted) name##_RB_FIND(head, wanted)
#define RB_NFIND(name, head, wanted) name##_RB_NFIND(head, wanted)
#define RB_NEXT(name, head, node) name##_RB_NEXT(node)
#define RB_PREV(name, head, node) name##_RB_PREV(node)
#define RB_MIN(name, head) name##_RB_MINMAX(head, RB_NEGINF)
#define RB_MAX(name, head) name##_RB_MINMAX(head, RB_INF)

#define RB_FOREACH(at, name, head) for ((at) = RB_MIN(name, head); (at) != NULL; (at) = name##_RB_NEXT(at))
#define RB_FOREACH_FROM(at, name, next) \
	for (; (at) != NULL && ((next) = name##_RB_NEXT(at), 1); (at) = (next))
#define RB_FOREACH_SAFE(at, name, head, next) \
	for ((at) = RB_MIN(name, head); (at) != NULL && ((next) = name##_RB_NEXT(at), 1); (at) = (next))
#define RB_FOREACH_REVERSE(at, name, head) for ((at) = RB_MAX(name, head); (at) != NULL; (at) = name##_RB_PREV(at))
#define RB_FOREACH_REVERSE_SAFE(at, name, head, previous) \
	for ((at) = RB_MAX(name, head); (at) != NULL && ((previous) = name##_RB_PREV(at), 1); (at) = (previous))

#define SPLAY_HEAD(name, type) RB_HEAD(name, type)
#define SPLAY_INITIALIZER(head) RB_INITIALIZER(head)
#define SPLAY_INIT(head) RB_INIT(head)
#define SPLAY_ENTRY(type) RB_ENTRY(type)
#define SPLAY_ROOT(head) RB_ROOT(head)
#define SPLAY_EMPTY(head) RB_EMPTY(head)
#define SPLAY_PROTOTYPE(name, type, field, compare) RB_PROTOTYPE_STATIC(name, type, field, compare)
#define SPLAY_GENERATE(name, type, field, compare) RB_GENERATE_STATIC(name, type, field, compare)
#define SPLAY_INSERT(name, head, node) RB_INSERT(name, head, node)
#define SPLAY_REMOVE(name, head, node) RB_REMOVE(name, head, node)
#define SPLAY_FIND(name, head, wanted) RB_FIND(name, head, wanted)
#define SPLAY_NEXT(name, head, node) RB_NEXT(name, head, node)
#define SPLAY_MIN(name, head) RB_MIN(name, head)
#define SPLAY_MAX(name, head) RB_MAX(name, head)
#define SPLAY_FOREACH(at, name, head) RB_FOREACH(at, name, head)

#endif
