#ifndef _SYS_QUEUE_H_
#define _SYS_QUEUE_H_

#include <stddef.h>

#define _QUEUE_OWNER(p, type, member) ((type *)(void *)((char *)(p) - offsetof(type, member)))

#define SLIST_HEAD(name, type) struct name { struct type *slh_first; }
#define SLIST_HEAD_INITIALIZER(head) { NULL }
#define SLIST_ENTRY(type) struct { struct type *sle_next; }

#define SLIST_EMPTY(head) ((head)->slh_first == NULL)
#define SLIST_FIRST(head) ((head)->slh_first)
#define SLIST_NEXT(elm, field) ((elm)->field.sle_next)

#define SLIST_INIT(head) \
	do { \
		(head)->slh_first = NULL; \
	} while (0)

#define SLIST_FOREACH(var, head, field) for ((var) = SLIST_FIRST(head); (var) != NULL; (var) = SLIST_NEXT(var, field))
#define SLIST_FOREACH_FROM(var, head, field) \
	for ((var) = (var) != NULL ? (var) : SLIST_FIRST(head); (var) != NULL; (var) = SLIST_NEXT(var, field))
#define SLIST_FOREACH_SAFE(var, head, field, tvar) \
	for ((var) = SLIST_FIRST(head); (var) != NULL && ((tvar) = SLIST_NEXT(var, field), 1); (var) = (tvar))

#define SLIST_INSERT_HEAD(head, elm, field) \
	do { \
		(elm)->field.sle_next = (head)->slh_first; \
		(head)->slh_first = (elm); \
	} while (0)
#define SLIST_INSERT_AFTER(listelm, elm, field) \
	do { \
		(elm)->field.sle_next = (listelm)->field.sle_next; \
		(listelm)->field.sle_next = (elm); \
	} while (0)
#define SLIST_REMOVE_HEAD(head, field) \
	do { \
		(head)->slh_first = (head)->slh_first->field.sle_next; \
	} while (0)
#define SLIST_REMOVE_AFTER(elm, field) \
	do { \
		(elm)->field.sle_next = (elm)->field.sle_next->field.sle_next; \
	} while (0)
#define SLIST_REMOVE(head, elm, type, field) \
	do { \
		if (SLIST_FIRST(head) == (elm)) { \
			SLIST_REMOVE_HEAD(head, field); \
		} else { \
			struct type *_queue_before = SLIST_FIRST(head); \
			while (SLIST_NEXT(_queue_before, field) != (elm)) \
				_queue_before = SLIST_NEXT(_queue_before, field); \
			SLIST_REMOVE_AFTER(_queue_before, field); \
		} \
	} while (0)
#define SLIST_SWAP(head1, head2, type) \
	do { \
		struct type *_queue_first = (head1)->slh_first; \
		(head1)->slh_first = (head2)->slh_first; \
		(head2)->slh_first = _queue_first; \
	} while (0)

#define STAILQ_HEAD(name, type) struct name { struct type *stqh_first; struct type **stqh_last; }
#define STAILQ_HEAD_INITIALIZER(head) { NULL, &(head).stqh_first }
#define STAILQ_ENTRY(type) struct { struct type *stqe_next; }

#define STAILQ_EMPTY(head) ((head)->stqh_first == NULL)
#define STAILQ_FIRST(head) ((head)->stqh_first)
#define STAILQ_NEXT(elm, field) ((elm)->field.stqe_next)

#define STAILQ_INIT(head) \
	do { \
		(head)->stqh_first = NULL; \
		(head)->stqh_last = &(head)->stqh_first; \
	} while (0)

#define STAILQ_FOREACH(var, head, field) for ((var) = STAILQ_FIRST(head); (var) != NULL; (var) = STAILQ_NEXT(var, field))
#define STAILQ_FOREACH_FROM(var, head, field) \
	for ((var) = (var) != NULL ? (var) : STAILQ_FIRST(head); (var) != NULL; (var) = STAILQ_NEXT(var, field))
#define STAILQ_FOREACH_SAFE(var, head, field, tvar) \
	for ((var) = STAILQ_FIRST(head); (var) != NULL && ((tvar) = STAILQ_NEXT(var, field), 1); (var) = (tvar))

#define STAILQ_INSERT_HEAD(head, elm, field) \
	do { \
		if (((elm)->field.stqe_next = (head)->stqh_first) == NULL) \
			(head)->stqh_last = &(elm)->field.stqe_next; \
		(head)->stqh_first = (elm); \
	} while (0)
#define STAILQ_INSERT_TAIL(head, elm, field) \
	do { \
		(elm)->field.stqe_next = NULL; \
		*(head)->stqh_last = (elm); \
		(head)->stqh_last = &(elm)->field.stqe_next; \
	} while (0)
#define STAILQ_INSERT_AFTER(head, listelm, elm, field) \
	do { \
		if (((elm)->field.stqe_next = (listelm)->field.stqe_next) == NULL) \
			(head)->stqh_last = &(elm)->field.stqe_next; \
		(listelm)->field.stqe_next = (elm); \
	} while (0)
#define STAILQ_REMOVE_HEAD(head, field) \
	do { \
		if (((head)->stqh_first = (head)->stqh_first->field.stqe_next) == NULL) \
			(head)->stqh_last = &(head)->stqh_first; \
	} while (0)
#define STAILQ_REMOVE_AFTER(head, elm, field) \
	do { \
		if (((elm)->field.stqe_next = (elm)->field.stqe_next->field.stqe_next) == NULL) \
			(head)->stqh_last = &(elm)->field.stqe_next; \
	} while (0)
#define STAILQ_CONCAT(head1, head2) \
	do { \
		if ((head2)->stqh_first != NULL) { \
			*(head1)->stqh_last = (head2)->stqh_first; \
			(head1)->stqh_last = (head2)->stqh_last; \
			STAILQ_INIT(head2); \
		} \
	} while (0)
#define STAILQ_LAST(head, type, field) \
	(STAILQ_EMPTY(head) ? (struct type *)NULL : _QUEUE_OWNER((head)->stqh_last, struct type, field.stqe_next))
#define STAILQ_REMOVE(head, elm, type, field) \
	do { \
		if (STAILQ_FIRST(head) == (elm)) { \
			STAILQ_REMOVE_HEAD(head, field); \
		} else { \
			struct type *_queue_before = STAILQ_FIRST(head); \
			while (STAILQ_NEXT(_queue_before, field) != (elm)) \
				_queue_before = STAILQ_NEXT(_queue_before, field); \
			STAILQ_REMOVE_AFTER(head, _queue_before, field); \
		} \
	} while (0)
#define STAILQ_SWAP(head1, head2, type) \
	do { \
		struct type *_queue_first = (head1)->stqh_first; \
		struct type **_queue_last = (head1)->stqh_last; \
		(head1)->stqh_first = (head2)->stqh_first; \
		(head1)->stqh_last = (head2)->stqh_last; \
		(head2)->stqh_first = _queue_first; \
		(head2)->stqh_last = _queue_last; \
		if ((head1)->stqh_first == NULL) \
			(head1)->stqh_last = &(head1)->stqh_first; \
		if ((head2)->stqh_first == NULL) \
			(head2)->stqh_last = &(head2)->stqh_first; \
	} while (0)

#define SIMPLEQ_HEAD(name, type) struct name { struct type *sqh_first; struct type **sqh_last; }
#define SIMPLEQ_HEAD_INITIALIZER(head) { NULL, &(head).sqh_first }
#define SIMPLEQ_ENTRY(type) struct { struct type *sqe_next; }

#define SIMPLEQ_EMPTY(head) ((head)->sqh_first == NULL)
#define SIMPLEQ_FIRST(head) ((head)->sqh_first)
#define SIMPLEQ_NEXT(elm, field) ((elm)->field.sqe_next)

#define SIMPLEQ_INIT(head) \
	do { \
		(head)->sqh_first = NULL; \
		(head)->sqh_last = &(head)->sqh_first; \
	} while (0)

#define SIMPLEQ_FOREACH(var, head, field) for ((var) = SIMPLEQ_FIRST(head); (var) != NULL; (var) = SIMPLEQ_NEXT(var, field))
#define SIMPLEQ_FOREACH_FROM(var, head, field) \
	for ((var) = (var) != NULL ? (var) : SIMPLEQ_FIRST(head); (var) != NULL; (var) = SIMPLEQ_NEXT(var, field))
#define SIMPLEQ_FOREACH_SAFE(var, head, field, tvar) \
	for ((var) = SIMPLEQ_FIRST(head); (var) != NULL && ((tvar) = SIMPLEQ_NEXT(var, field), 1); (var) = (tvar))

#define SIMPLEQ_INSERT_HEAD(head, elm, field) \
	do { \
		if (((elm)->field.sqe_next = (head)->sqh_first) == NULL) \
			(head)->sqh_last = &(elm)->field.sqe_next; \
		(head)->sqh_first = (elm); \
	} while (0)
#define SIMPLEQ_INSERT_TAIL(head, elm, field) \
	do { \
		(elm)->field.sqe_next = NULL; \
		*(head)->sqh_last = (elm); \
		(head)->sqh_last = &(elm)->field.sqe_next; \
	} while (0)
#define SIMPLEQ_INSERT_AFTER(head, listelm, elm, field) \
	do { \
		if (((elm)->field.sqe_next = (listelm)->field.sqe_next) == NULL) \
			(head)->sqh_last = &(elm)->field.sqe_next; \
		(listelm)->field.sqe_next = (elm); \
	} while (0)
#define SIMPLEQ_REMOVE_HEAD(head, field) \
	do { \
		if (((head)->sqh_first = (head)->sqh_first->field.sqe_next) == NULL) \
			(head)->sqh_last = &(head)->sqh_first; \
	} while (0)
#define SIMPLEQ_REMOVE_AFTER(head, elm, field) \
	do { \
		if (((elm)->field.sqe_next = (elm)->field.sqe_next->field.sqe_next) == NULL) \
			(head)->sqh_last = &(elm)->field.sqe_next; \
	} while (0)
#define SIMPLEQ_CONCAT(head1, head2) \
	do { \
		if ((head2)->sqh_first != NULL) { \
			*(head1)->sqh_last = (head2)->sqh_first; \
			(head1)->sqh_last = (head2)->sqh_last; \
			SIMPLEQ_INIT(head2); \
		} \
	} while (0)
#define SIMPLEQ_LAST(head, type, field) \
	(SIMPLEQ_EMPTY(head) ? (struct type *)NULL : _QUEUE_OWNER((head)->sqh_last, struct type, field.sqe_next))
#define SIMPLEQ_REMOVE(head, elm, type, field) \
	do { \
		if (SIMPLEQ_FIRST(head) == (elm)) { \
			SIMPLEQ_REMOVE_HEAD(head, field); \
		} else { \
			struct type *_queue_before = SIMPLEQ_FIRST(head); \
			while (SIMPLEQ_NEXT(_queue_before, field) != (elm)) \
				_queue_before = SIMPLEQ_NEXT(_queue_before, field); \
			SIMPLEQ_REMOVE_AFTER(head, _queue_before, field); \
		} \
	} while (0)
#define SIMPLEQ_SWAP(head1, head2, type) \
	do { \
		struct type *_queue_first = (head1)->sqh_first; \
		struct type **_queue_last = (head1)->sqh_last; \
		(head1)->sqh_first = (head2)->sqh_first; \
		(head1)->sqh_last = (head2)->sqh_last; \
		(head2)->sqh_first = _queue_first; \
		(head2)->sqh_last = _queue_last; \
		if ((head1)->sqh_first == NULL) \
			(head1)->sqh_last = &(head1)->sqh_first; \
		if ((head2)->sqh_first == NULL) \
			(head2)->sqh_last = &(head2)->sqh_first; \
	} while (0)

#define LIST_HEAD(name, type) struct name { struct type *lh_first; }
#define LIST_HEAD_INITIALIZER(head) { NULL }
#define LIST_ENTRY(type) struct { struct type *le_next; struct type **le_prev; }

#define LIST_EMPTY(head) ((head)->lh_first == NULL)
#define LIST_FIRST(head) ((head)->lh_first)
#define LIST_NEXT(elm, field) ((elm)->field.le_next)
#define LIST_PREV(elm, head, type, field) \
	((elm)->field.le_prev == &LIST_FIRST(head) ? (struct type *)NULL \
	                                          : _QUEUE_OWNER((elm)->field.le_prev, struct type, field.le_next))

#define LIST_INIT(head) \
	do { \
		(head)->lh_first = NULL; \
	} while (0)

#define LIST_FOREACH(var, head, field) for ((var) = LIST_FIRST(head); (var) != NULL; (var) = LIST_NEXT(var, field))
#define LIST_FOREACH_SAFE(var, head, field, tvar) \
	for ((var) = LIST_FIRST(head); (var) != NULL && ((tvar) = LIST_NEXT(var, field), 1); (var) = (tvar))

#define LIST_INSERT_HEAD(head, elm, field) \
	do { \
		if (((elm)->field.le_next = (head)->lh_first) != NULL) \
			(head)->lh_first->field.le_prev = &(elm)->field.le_next; \
		(head)->lh_first = (elm); \
		(elm)->field.le_prev = &(head)->lh_first; \
	} while (0)
#define LIST_INSERT_AFTER(listelm, elm, field) \
	do { \
		if (((elm)->field.le_next = (listelm)->field.le_next) != NULL) \
			(listelm)->field.le_next->field.le_prev = &(elm)->field.le_next; \
		(listelm)->field.le_next = (elm); \
		(elm)->field.le_prev = &(listelm)->field.le_next; \
	} while (0)
#define LIST_INSERT_BEFORE(listelm, elm, field) \
	do { \
		(elm)->field.le_prev = (listelm)->field.le_prev; \
		(elm)->field.le_next = (listelm); \
		*(listelm)->field.le_prev = (elm); \
		(listelm)->field.le_prev = &(elm)->field.le_next; \
	} while (0)
#define LIST_REMOVE(elm, field) \
	do { \
		if ((elm)->field.le_next != NULL) \
			(elm)->field.le_next->field.le_prev = (elm)->field.le_prev; \
		*(elm)->field.le_prev = (elm)->field.le_next; \
	} while (0)
#define LIST_REPLACE(elm, elm2, field) \
	do { \
		if (((elm2)->field.le_next = (elm)->field.le_next) != NULL) \
			(elm2)->field.le_next->field.le_prev = &(elm2)->field.le_next; \
		(elm2)->field.le_prev = (elm)->field.le_prev; \
		*(elm2)->field.le_prev = (elm2); \
	} while (0)

#define TAILQ_HEAD(name, type) struct name { struct type *tqh_first; struct type **tqh_last; }
#define TAILQ_HEAD_INITIALIZER(head) { NULL, &(head).tqh_first }
#define TAILQ_ENTRY(type) struct { struct type *tqe_next; struct type **tqe_prev; }

#define TAILQ_EMPTY(head) ((head)->tqh_first == NULL)
#define TAILQ_FIRST(head) ((head)->tqh_first)
#define TAILQ_NEXT(elm, field) ((elm)->field.tqe_next)
#define TAILQ_END(head) NULL
#define TAILQ_LAST(head, headname) (*(((struct headname *)(void *)((head)->tqh_last))->tqh_last))
#define TAILQ_PREV(elm, headname, field) (*(((struct headname *)(void *)((elm)->field.tqe_prev))->tqh_last))

#define TAILQ_INIT(head) \
	do { \
		(head)->tqh_first = NULL; \
		(head)->tqh_last = &(head)->tqh_first; \
	} while (0)

#define TAILQ_FOREACH(var, head, field) for ((var) = TAILQ_FIRST(head); (var) != NULL; (var) = TAILQ_NEXT(var, field))
#define TAILQ_FOREACH_FROM(var, head, field) \
	for ((var) = (var) != NULL ? (var) : TAILQ_FIRST(head); (var) != NULL; (var) = TAILQ_NEXT(var, field))
#define TAILQ_FOREACH_SAFE(var, head, field, tvar) \
	for ((var) = TAILQ_FIRST(head); (var) != NULL && ((tvar) = TAILQ_NEXT(var, field), 1); (var) = (tvar))
#define TAILQ_FOREACH_REVERSE(var, head, headname, field) \
	for ((var) = TAILQ_LAST(head, headname); (var) != NULL; (var) = TAILQ_PREV(var, headname, field))
#define TAILQ_FOREACH_REVERSE_SAFE(var, head, headname, field, tvar) \
	for ((var) = TAILQ_LAST(head, headname); (var) != NULL && ((tvar) = TAILQ_PREV(var, headname, field), 1); \
	     (var) = (tvar))

#define TAILQ_INSERT_HEAD(head, elm, field) \
	do { \
		if (((elm)->field.tqe_next = (head)->tqh_first) != NULL) \
			(head)->tqh_first->field.tqe_prev = &(elm)->field.tqe_next; \
		else \
			(head)->tqh_last = &(elm)->field.tqe_next; \
		(head)->tqh_first = (elm); \
		(elm)->field.tqe_prev = &(head)->tqh_first; \
	} while (0)
#define TAILQ_INSERT_TAIL(head, elm, field) \
	do { \
		(elm)->field.tqe_next = NULL; \
		(elm)->field.tqe_prev = (head)->tqh_last; \
		*(head)->tqh_last = (elm); \
		(head)->tqh_last = &(elm)->field.tqe_next; \
	} while (0)
#define TAILQ_INSERT_AFTER(head, listelm, elm, field) \
	do { \
		if (((elm)->field.tqe_next = (listelm)->field.tqe_next) != NULL) \
			(elm)->field.tqe_next->field.tqe_prev = &(elm)->field.tqe_next; \
		else \
			(head)->tqh_last = &(elm)->field.tqe_next; \
		(listelm)->field.tqe_next = (elm); \
		(elm)->field.tqe_prev = &(listelm)->field.tqe_next; \
	} while (0)
#define TAILQ_INSERT_BEFORE(listelm, elm, field) \
	do { \
		(elm)->field.tqe_prev = (listelm)->field.tqe_prev; \
		(elm)->field.tqe_next = (listelm); \
		*(listelm)->field.tqe_prev = (elm); \
		(listelm)->field.tqe_prev = &(elm)->field.tqe_next; \
	} while (0)
#define TAILQ_REMOVE(head, elm, field) \
	do { \
		if ((elm)->field.tqe_next != NULL) \
			(elm)->field.tqe_next->field.tqe_prev = (elm)->field.tqe_prev; \
		else \
			(head)->tqh_last = (elm)->field.tqe_prev; \
		*(elm)->field.tqe_prev = (elm)->field.tqe_next; \
	} while (0)
#define TAILQ_REPLACE(head, elm, elm2, field) \
	do { \
		if (((elm2)->field.tqe_next = (elm)->field.tqe_next) != NULL) \
			(elm2)->field.tqe_next->field.tqe_prev = &(elm2)->field.tqe_next; \
		else \
			(head)->tqh_last = &(elm2)->field.tqe_next; \
		(elm2)->field.tqe_prev = (elm)->field.tqe_prev; \
		*(elm2)->field.tqe_prev = (elm2); \
	} while (0)
#define TAILQ_CONCAT(head1, head2, field) \
	do { \
		if ((head2)->tqh_first != NULL) { \
			*(head1)->tqh_last = (head2)->tqh_first; \
			(head2)->tqh_first->field.tqe_prev = (head1)->tqh_last; \
			(head1)->tqh_last = (head2)->tqh_last; \
			TAILQ_INIT(head2); \
		} \
	} while (0)

#endif
