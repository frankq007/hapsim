#define _GNU_SOURCE
#include "semantics.h"

#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define HAPSIM_TOKEN_PREFIX 0x4841505300000000ULL /* "HAPS" in the high word */

/* A single mutex protects the parcel table, the object table, the fd lists,
 * the broker index and the SA registry.  This is a start-up-time core: the
 * documented assumption is that the framework enters these entry points from
 * one thread while the process initialises.  The lock still makes the tables
 * safe if a later closure calls from a worker thread too.  Retain/release and
 * close operations are collected and run after the mutex is dropped, except
 * the initial retain in handle_put/parcel_append: under the start-up
 * single-thread assumption the real IncStrongRef cannot re-enter the shim. */
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static int g_init;

static HapsimSemLogFn g_log;
static HapsimSemRetainFn g_retain;
static HapsimSemReleaseFn g_release;
static int g_ops_ok;

/* ---- logging ----------------------------------------------------------- */

void hapsim_sem_set_logger(HapsimSemLogFn fn)
{
    g_log = fn;
}

int hapsim_sem_set_handle_ops(HapsimSemRetainFn retain, HapsimSemReleaseFn release)
{
    g_retain = retain;
    g_release = release;
    g_ops_ok = retain != NULL && release != NULL;
    return g_ops_ok ? 0 : -1;
}

void hapsim_sem_log(const char *line)
{
    if (g_log != NULL)
        g_log(line);
}

static void sem_logf(const char *fmt, ...)
{
    if (g_log == NULL)
        return;
    char line[512];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(line, sizeof line, fmt, ap);
    va_end(ap);
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_sem_log(line);
}

void hapsim_sem_init(void)
{
    if (g_init)
        return;
    pthread_mutex_lock(&g_lock);
    g_init = 1;
    pthread_mutex_unlock(&g_lock);
}

/* ---- parcel table ------------------------------------------------------ */

typedef struct {
    uint64_t id;
    int fd;
} FdRec;

typedef struct {
    void *self;
    int used;
    uint64_t *objs; /* object ids this parcel owns a reference for */
    size_t nobj;
    size_t ocap;
    FdRec *fds; /* dup'ed descriptors this parcel owns */
    size_t nfds;
    size_t fcap;
} ParcelSlot;

#define PARCEL_INIT 32
#define PARCEL_MAX 4096
#define FD_PER_PARCEL_MAX 256
#define OBJ_PER_PARCEL_MAX 1024

static ParcelSlot *g_parcels;
static size_t g_parcel_cap;
static size_t g_parcel_used;

/* defined with the object table below */
static int obj_release_locked(uint64_t id, void **out);

/* caller holds g_lock */
static ParcelSlot *parcel_find_locked(const void *self)
{
    for (size_t i = 0; i < g_parcel_cap; i++) {
        if (g_parcels[i].used && g_parcels[i].self == self)
            return &g_parcels[i];
    }
    return NULL;
}

/* caller holds g_lock */
static int parcel_grow_locked(void)
{
    size_t next = g_parcel_cap == 0 ? PARCEL_INIT : g_parcel_cap * 2;
    if (next > PARCEL_MAX)
        return -1;
    ParcelSlot *grown = realloc(g_parcels, next * sizeof(*grown));
    if (grown == NULL)
        return -1;
    memset(grown + g_parcel_cap, 0, (next - g_parcel_cap) * sizeof(*grown));
    g_parcels = grown;
    g_parcel_cap = next;
    return 0;
}

int hapsim_parcel_register(void *self)
{
    if (self == NULL)
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    ParcelSlot *slot = parcel_find_locked(self);
    if (slot != NULL) {
        pthread_mutex_unlock(&g_lock);
        return HAPSIM_IPC_OK; /* idempotent: a second ctor on the same object */
    }
    if (g_parcel_used == g_parcel_cap && parcel_grow_locked() != 0) {
        pthread_mutex_unlock(&g_lock);
        sem_logf("HAPSIM-SHIM-FAIL reason=parcel-table-full self=%p\n", self);
        return HAPSIM_IPC_ERR_FULL;
    }
    for (size_t i = 0; i < g_parcel_cap; i++) {
        if (g_parcels[i].used)
            continue;
        slot = &g_parcels[i];
        memset(slot, 0, sizeof(*slot));
        slot->self = self;
        slot->used = 1;
        g_parcel_used++;
        pthread_mutex_unlock(&g_lock);
        return HAPSIM_IPC_OK;
    }
    pthread_mutex_unlock(&g_lock);
    return HAPSIM_IPC_ERR_FULL;
}

int hapsim_parcel_known(const void *self)
{
    if (self == NULL)
        return 0;
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    int known = parcel_find_locked(self) != NULL;
    pthread_mutex_unlock(&g_lock);
    return known;
}

void hapsim_parcel_release(void *self)
{
    if (self == NULL)
        return;
    hapsim_sem_init();

    typedef struct {
        void *refs;
        uint64_t id;
    } ReleaseRec;
    ReleaseRec *refs_to_release = NULL;
    size_t refs_n = 0;
    int *fds_to_close = NULL;
    size_t fds_n = 0;

    pthread_mutex_lock(&g_lock);
    ParcelSlot *slot = parcel_find_locked(self);
    if (slot == NULL) {
        pthread_mutex_unlock(&g_lock);
        return;
    }
    if (slot->nobj > 0) {
        refs_to_release = calloc(slot->nobj, sizeof(*refs_to_release));
        if (refs_to_release == NULL) {
            /* Fail-safe: leak the references rather than run a destructor
             * under the lock.  A leak is visible; a deadlock is not. */
            sem_logf("HAPSIM-SHIM-FAIL reason=parcel-release-alloc self=%p\n", self);
        }
    }
    if (slot->nfds > 0) {
        fds_to_close = calloc(slot->nfds, sizeof(*fds_to_close));
        if (fds_to_close == NULL)
            sem_logf("HAPSIM-SHIM-FAIL reason=parcel-release-alloc self=%p\n", self);
    }
    for (size_t i = 0; i < slot->nobj; i++) {
        uint64_t id = slot->objs[i];
        void *refs = NULL;
        if (obj_release_locked(id, &refs) && refs_to_release != NULL) {
            refs_to_release[refs_n].refs = refs;
            refs_to_release[refs_n].id = id;
            refs_n++;
        }
    }
    for (size_t i = 0; i < slot->nfds; i++) {
        if (fds_to_close != NULL)
            fds_to_close[fds_n++] = slot->fds[i].fd;
    }
    free(slot->objs);
    free(slot->fds);
    memset(slot, 0, sizeof(*slot));
    if (g_parcel_used > 0)
        g_parcel_used--;
    pthread_mutex_unlock(&g_lock);

    for (size_t i = 0; i < refs_n; i++) {
        if (g_release != NULL)
            g_release(refs_to_release[i].refs,
                      (const void *)(uintptr_t)refs_to_release[i].id);
    }
    for (size_t i = 0; i < fds_n; i++)
        (void)close(fds_to_close[i]);
    free(refs_to_release);
    free(fds_to_close);
}

/* ---- object handle table ---------------------------------------------- */

typedef struct {
    void *refs;
    uint32_t gen;
    uint8_t kind;
    uint8_t alive;
    /* How many parcels share this retained reference via Append.  Each parcel
     * is one owner and releases exactly one reference when destroyed; the slot
     * only becomes reusable when the last owner goes away. */
    uint32_t owners;
} ObjSlot;

#define OBJ_INIT 64
#define OBJ_MAX 65535 /* 16-bit index keeps ids distinctive */

static ObjSlot *g_objs;
static size_t g_obj_cap;
static uint32_t g_obj_gen; /* generation seed; ids stay unique over reuse */

static uint64_t make_id(size_t index, uint32_t gen)
{
    return ((uint64_t)gen << 32) | (uint64_t)(index + 1);
}

/* caller holds g_lock.  Drops one parcel's ownership of `id` and hands that
 * ownership's reference back to the caller for a single release.  When other
 * parcels still share it (owners > 1) the slot stays alive for them; when this
 * was the last owner the slot is retired and its id becomes stale. */
static int obj_release_locked(uint64_t id, void **out)
{
    size_t index = (size_t)(id & 0xffffffffu);
    uint32_t gen = (uint32_t)(id >> 32);
    if (index == 0 || index > g_obj_cap)
        return 0;
    ObjSlot *slot = &g_objs[index - 1];
    if (!slot->alive || slot->gen != gen)
        return 0;
    if (out != NULL)
        *out = slot->refs;
    if (slot->owners > 1) {
        slot->owners--;
        return 1;
    }
    slot->alive = 0;
    slot->gen = ++g_obj_gen;
    slot->refs = NULL;
    slot->owners = 0;
    return 1;
}

/* caller holds g_lock.  Adds one more parcel owner to a live id and returns
 * the reference to retain once for it. */
static int obj_share_locked(uint64_t id, void **out_refs)
{
    size_t index = (size_t)(id & 0xffffffffu);
    uint32_t gen = (uint32_t)(id >> 32);
    if (index == 0 || index > g_obj_cap)
        return 0;
    ObjSlot *slot = &g_objs[index - 1];
    if (!slot->alive || slot->gen != gen)
        return 0;
    slot->owners++;
    if (out_refs != NULL)
        *out_refs = slot->refs;
    return 1;
}

static int obj_grow_locked(void)
{
    size_t next = g_obj_cap == 0 ? OBJ_INIT : g_obj_cap * 2;
    if (next > OBJ_MAX)
        return -1;
    ObjSlot *grown = realloc(g_objs, next * sizeof(*grown));
    if (grown == NULL)
        return -1;
    memset(grown + g_obj_cap, 0, (next - g_obj_cap) * sizeof(*grown));
    g_objs = grown;
    g_obj_cap = next;
    return 0;
}

int hapsim_handle_put(void *parcel, void *refs, int kind, uint64_t *out_id)
{
    if (refs == NULL || out_id == NULL)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    if (kind != HAPSIM_HANDLE_REMOTE && kind != HAPSIM_HANDLE_ASHMEM)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    hapsim_sem_init();
    if (!g_ops_ok) {
        sem_logf("HAPSIM-SHIM-FAIL reason=handle-ops-unavailable\n");
        return HAPSIM_IPC_ERR_NO_REAL_LIB;
    }
    if (!hapsim_parcel_known(parcel)) {
        sem_logf("HAPSIM-SHIM-FAIL reason=handle-put-unknown-parcel parcel=%p\n", parcel);
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    }

    uint64_t id = 0;
    int rc = HAPSIM_IPC_OK;
    pthread_mutex_lock(&g_lock);
    ParcelSlot *pslot = parcel_find_locked(parcel);
    if (pslot == NULL) {
        rc = HAPSIM_IPC_ERR_INVALID_PARCEL;
        goto out;
    }
    if (pslot->nobj >= OBJ_PER_PARCEL_MAX) {
        rc = HAPSIM_IPC_ERR_FULL;
        goto out;
    }
    if (pslot->nobj == pslot->ocap) {
        size_t next = pslot->ocap == 0 ? 8 : pslot->ocap * 2;
        if (next > OBJ_PER_PARCEL_MAX)
            next = OBJ_PER_PARCEL_MAX;
        uint64_t *grown = realloc(pslot->objs, next * sizeof(*grown));
        if (grown == NULL) {
            rc = HAPSIM_IPC_ERR_FULL;
            goto out;
        }
        pslot->objs = grown;
        pslot->ocap = next;
    }
    size_t index = SIZE_MAX;
    for (size_t i = 0; i < g_obj_cap; i++) {
        if (!g_objs[i].alive) {
            index = i;
            break;
        }
    }
    if (index == SIZE_MAX) {
        if (obj_grow_locked() != 0) {
            rc = HAPSIM_IPC_ERR_FULL;
            goto out;
        }
        index = g_obj_cap == OBJ_INIT ? 0 : g_obj_cap / 2;
        /* find the first free slot in the newly grown half */
        for (size_t i = index; i < g_obj_cap; i++) {
            if (!g_objs[i].alive) {
                index = i;
                break;
            }
        }
    }
    ObjSlot *slot = &g_objs[index];
    slot->refs = refs;
    slot->kind = (uint8_t)kind;
    slot->alive = 1;
    slot->owners = 1;
    slot->gen = ++g_obj_gen;
    id = make_id(index, slot->gen);
    pslot->objs[pslot->nobj++] = id;
    *out_id = id;
    /* RefBase::IncStrongRef cannot re-enter the shim; take the ownership
     * reference while the lock is held so the slot and the reference agree. */
    g_retain(refs, (const void *)(uintptr_t)id);

out:
    pthread_mutex_unlock(&g_lock);
    if (rc != HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-FAIL reason=handle-put rc=%d\n", rc);
    return rc;
}

int hapsim_handle_get(uint64_t id, int kind, void **out_refs)
{
    if (out_refs == NULL)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    *out_refs = NULL;
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    size_t index = (size_t)(id & 0xffffffffu);
    uint32_t gen = (uint32_t)(id >> 32);
    int rc = HAPSIM_IPC_ERR_INVALID_HANDLE;
    if (index != 0 && index <= g_obj_cap) {
        ObjSlot *slot = &g_objs[index - 1];
        if (slot->alive && slot->gen == gen && slot->kind == (uint8_t)kind) {
            *out_refs = slot->refs;
            rc = HAPSIM_IPC_OK;
        }
    }
    pthread_mutex_unlock(&g_lock);
    if (rc != HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-FAIL reason=bad-handle id=%llu kind=%d\n",
                 (unsigned long long)id, kind);
    return rc;
}

int hapsim_handle_live(uint64_t id, int kind)
{
    /* Do not log a failure for a probe: a forged/live check is not an error. */
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    size_t index = (size_t)(id & 0xffffffffu);
    uint32_t gen = (uint32_t)(id >> 32);
    int live = 0;
    if (index != 0 && index <= g_obj_cap) {
        ObjSlot *slot = &g_objs[index - 1];
        live = slot->alive && slot->gen == gen && slot->kind == (uint8_t)kind;
    }
    pthread_mutex_unlock(&g_lock);
    return live;
}

/* ---- fd table ---------------------------------------------------------- */

/* Fd ids are process-global, not per-parcel sequence numbers: Append copies a
 * source parcel's blob id into the destination, and the destination's table
 * must be able to hold that same id without colliding with its own. */
static uint64_t g_fd_id_seq;

int hapsim_fd_put(void *parcel, int fd, uint64_t *out_id)
{
    if (out_id == NULL || fd < 0)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    hapsim_sem_init();
    int copy = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (copy < 0) {
        sem_logf("HAPSIM-SHIM-FAIL reason=fd-dup errno=%d\n", errno);
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    }
    int rc = HAPSIM_IPC_OK;
    pthread_mutex_lock(&g_lock);
    ParcelSlot *pslot = parcel_find_locked(parcel);
    if (pslot == NULL) {
        rc = HAPSIM_IPC_ERR_INVALID_PARCEL;
        goto out;
    }
    if (pslot->nfds >= FD_PER_PARCEL_MAX) {
        rc = HAPSIM_IPC_ERR_FULL;
        goto out;
    }
    if (pslot->nfds == pslot->fcap) {
        size_t next = pslot->fcap == 0 ? 8 : pslot->fcap * 2;
        if (next > FD_PER_PARCEL_MAX)
            next = FD_PER_PARCEL_MAX;
        FdRec *grown = realloc(pslot->fds, next * sizeof(*grown));
        if (grown == NULL) {
            rc = HAPSIM_IPC_ERR_FULL;
            goto out;
        }
        pslot->fds = grown;
        pslot->fcap = next;
    }
    uint64_t id = ++g_fd_id_seq;
    pslot->fds[pslot->nfds].id = id;
    pslot->fds[pslot->nfds].fd = copy;
    pslot->nfds++;
    *out_id = id;

out:
    pthread_mutex_unlock(&g_lock);
    if (rc != HAPSIM_IPC_OK) {
        (void)close(copy);
        sem_logf("HAPSIM-SHIM-FAIL reason=fd-put rc=%d\n", rc);
    }
    return rc;
}

int hapsim_fd_get(void *parcel, uint64_t id, int *out_fd)
{
    if (out_fd == NULL)
        return HAPSIM_IPC_ERR_INVALID_HANDLE;
    *out_fd = -1;
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    ParcelSlot *pslot = parcel_find_locked(parcel);
    int rc = HAPSIM_IPC_ERR_INVALID_HANDLE;
    if (pslot == NULL) {
        rc = HAPSIM_IPC_ERR_INVALID_PARCEL;
    } else {
        for (size_t i = 0; i < pslot->nfds; i++) {
            if (pslot->fds[i].id == id) {
                int copy = fcntl(pslot->fds[i].fd, F_DUPFD_CLOEXEC, 0);
                if (copy < 0) {
                    rc = HAPSIM_IPC_ERR_INVALID_HANDLE;
                } else {
                    *out_fd = copy;
                    rc = HAPSIM_IPC_OK;
                }
                break;
            }
        }
    }
    pthread_mutex_unlock(&g_lock);
    if (rc != HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-FAIL reason=fd-get id=%llu rc=%d\n",
                 (unsigned long long)id, rc);
    return rc;
}

int hapsim_parcel_has_fds(const void *self)
{
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    ParcelSlot *pslot = parcel_find_locked(self);
    int has = pslot != NULL && pslot->nfds > 0;
    pthread_mutex_unlock(&g_lock);
    return has;
}

/* Merge local ownership after the real Append copied the raw buffer.  The
 * source's blob ids are now byte-present in the destination, so the
 * destination table gains the same ids: objects count one more owner (and take
 * one more reference), fds are duplicated under their globally unique id. */
int hapsim_parcel_append(void *dst, void *src)
{
    if (dst == NULL || src == NULL)
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    if (dst == src)
        return HAPSIM_IPC_OK; /* self-append: nothing to duplicate */
    hapsim_sem_init();
    int rc = HAPSIM_IPC_OK;
    pthread_mutex_lock(&g_lock);
    ParcelSlot *d = parcel_find_locked(dst);
    ParcelSlot *s = parcel_find_locked(src);
    if (d == NULL || s == NULL) {
        rc = HAPSIM_IPC_ERR_INVALID_PARCEL;
        goto out;
    }
    if (s->nobj > OBJ_PER_PARCEL_MAX - d->nobj ||
        s->nfds > FD_PER_PARCEL_MAX - d->nfds) {
        rc = HAPSIM_IPC_ERR_FULL;
        goto out;
    }
    if (s->nobj > 0 && d->ocap < d->nobj + s->nobj) {
        size_t need = d->nobj + s->nobj;
        size_t next = d->ocap == 0 ? 8 : d->ocap;
        while (next < need)
            next *= 2;
        if (next > OBJ_PER_PARCEL_MAX)
            next = OBJ_PER_PARCEL_MAX;
        uint64_t *grown = realloc(d->objs, next * sizeof(*grown));
        if (grown == NULL) {
            rc = HAPSIM_IPC_ERR_FULL;
            goto out;
        }
        d->objs = grown;
        d->ocap = next;
    }
    if (s->nfds > 0 && d->fcap < d->nfds + s->nfds) {
        size_t need = d->nfds + s->nfds;
        size_t next = d->fcap == 0 ? 8 : d->fcap;
        while (next < need)
            next *= 2;
        if (next > FD_PER_PARCEL_MAX)
            next = FD_PER_PARCEL_MAX;
        FdRec *grown = realloc(d->fds, next * sizeof(*grown));
        if (grown == NULL) {
            rc = HAPSIM_IPC_ERR_FULL;
            goto out;
        }
        d->fds = grown;
        d->fcap = next;
    }
    for (size_t i = 0; i < s->nobj; i++) {
        uint64_t id = s->objs[i];
        void *refs = NULL;
        if (!obj_share_locked(id, &refs)) {
            sem_logf("HAPSIM-SHIM-FAIL reason=append-stale-object id=%llu\n",
                     (unsigned long long)id);
            continue;
        }
        d->objs[d->nobj++] = id;
        /* Same rule as handle_put: one reference per parcel owner, taken under
         * the lock (the start-up single-thread assumption). */
        g_retain(refs, (const void *)(uintptr_t)id);
    }
    for (size_t i = 0; i < s->nfds; i++) {
        int copy = fcntl(s->fds[i].fd, F_DUPFD_CLOEXEC, 0);
        if (copy < 0) {
            sem_logf("HAPSIM-SHIM-FAIL reason=append-fd-dup errno=%d\n", errno);
            rc = HAPSIM_IPC_ERR_INVALID_HANDLE;
            break; /* keep what was already merged; dst releases it */
        }
        d->fds[d->nfds].id = s->fds[i].id;
        d->fds[d->nfds].fd = copy;
        d->nfds++;
    }
out:
    pthread_mutex_unlock(&g_lock);
    if (rc != HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-FAIL reason=parcel-append rc=%d\n", rc);
    return rc;
}

/* ---- broker registration index ---------------------------------------- */

#define BROKER_MAX 256
#define BROKER_NAME_MAX 128

typedef struct {
    char name[BROKER_NAME_MAX];
    const void *delegator;
} BrokerRec;

static BrokerRec g_brokers[BROKER_MAX];
static size_t g_broker_unique;
static size_t g_broker_observations;

int hapsim_broker_record(const char *utf8_name, const void *delegator, uint32_t *out_index)
{
    if (utf8_name == NULL || utf8_name[0] == '\0')
        utf8_name = "<unknown>";
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    g_broker_observations++;
    for (size_t i = 0; i < g_broker_unique; i++) {
        if (strncmp(g_brokers[i].name, utf8_name, BROKER_NAME_MAX - 1) == 0) {
            if (out_index != NULL)
                *out_index = (uint32_t)i;
            pthread_mutex_unlock(&g_lock);
            return HAPSIM_IPC_OK;
        }
    }
    int rc = HAPSIM_IPC_OK;
    if (g_broker_unique >= BROKER_MAX) {
        rc = HAPSIM_IPC_ERR_FULL;
    } else {
        size_t i = g_broker_unique++;
        snprintf(g_brokers[i].name, sizeof g_brokers[i].name, "%s", utf8_name);
        g_brokers[i].delegator = delegator;
        if (out_index != NULL)
            *out_index = (uint32_t)i;
    }
    pthread_mutex_unlock(&g_lock);
    return rc;
}

int hapsim_broker_record_if_ok(int ok, const char *utf8_name, const void *delegator,
                               uint32_t *out_index)
{
    /* The local index is an observation of the real registry.  A failed real
     * Register must not make contains()/unique() disagree with it. */
    if (ok != 1)
        return HAPSIM_IPC_OK;
    return hapsim_broker_record(utf8_name, delegator, out_index);
}

void hapsim_broker_remove(const char *utf8_name)
{
    if (utf8_name == NULL)
        return;
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    for (size_t i = 0; i < g_broker_unique; i++) {
        if (strncmp(g_brokers[i].name, utf8_name, BROKER_NAME_MAX - 1) != 0)
            continue;
        for (size_t j = i + 1; j < g_broker_unique; j++)
            g_brokers[j - 1] = g_brokers[j];
        g_broker_unique--;
        memset(&g_brokers[g_broker_unique], 0, sizeof(g_brokers[g_broker_unique]));
        break;
    }
    pthread_mutex_unlock(&g_lock);
}

size_t hapsim_broker_count(void)
{
    pthread_mutex_lock(&g_lock);
    size_t n = g_broker_observations;
    pthread_mutex_unlock(&g_lock);
    return n;
}

size_t hapsim_broker_unique(void)
{
    pthread_mutex_lock(&g_lock);
    size_t n = g_broker_unique;
    pthread_mutex_unlock(&g_lock);
    return n;
}

int hapsim_broker_contains(const char *utf8_name)
{
    if (utf8_name == NULL)
        return 0;
    pthread_mutex_lock(&g_lock);
    int found = 0;
    for (size_t i = 0; i < g_broker_unique; i++) {
        if (strncmp(g_brokers[i].name, utf8_name, BROKER_NAME_MAX - 1) == 0) {
            found = 1;
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
    return found;
}

/* ---- local SA registry + dispatch ------------------------------------- */

#define SA_MAX 64
#define SA_NAME_MAX 96

typedef struct {
    uint32_t id;
    char name[SA_NAME_MAX];
    void *stub;
    HapsimSaHandlerFn handler;
    int used;
} SaRec;

static SaRec g_sas[SA_MAX];
static size_t g_sa_count;

int hapsim_sa_register(uint32_t sa_id, const char *name, void *stub, HapsimSaHandlerFn handler)
{
    if (name == NULL)
        name = "<unnamed>";
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    int rc = HAPSIM_IPC_OK;
    for (size_t i = 0; i < SA_MAX; i++) {
        if (g_sas[i].used && g_sas[i].id == sa_id) {
            rc = HAPSIM_IPC_ERR_EXISTS;
            goto out;
        }
    }
    for (size_t i = 0; i < SA_MAX; i++) {
        if (!g_sas[i].used) {
            g_sas[i].used = 1;
            g_sas[i].id = sa_id;
            g_sas[i].stub = stub;
            g_sas[i].handler = handler;
            snprintf(g_sas[i].name, sizeof g_sas[i].name, "%s", name);
            g_sa_count++;
            goto out;
        }
    }
    rc = HAPSIM_IPC_ERR_FULL;

out:
    pthread_mutex_unlock(&g_lock);
    if (rc == HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-SA-REGISTER saId=%u name=%s stub=%p\n", sa_id, name, stub);
    else
        sem_logf("HAPSIM-SHIM-FAIL reason=sa-register saId=%u rc=%d\n", sa_id, rc);
    return rc;
}

int hapsim_sa_unregister(uint32_t sa_id)
{
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    int rc = HAPSIM_IPC_ERR_UNKNOWN_OBJECT;
    for (size_t i = 0; i < SA_MAX; i++) {
        if (g_sas[i].used && g_sas[i].id == sa_id) {
            g_sas[i].used = 0;
            g_sas[i].stub = NULL;
            g_sas[i].handler = NULL;
            g_sas[i].name[0] = '\0';
            if (g_sa_count > 0)
                g_sa_count--;
            rc = HAPSIM_IPC_OK;
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
    if (rc == HAPSIM_IPC_OK)
        sem_logf("HAPSIM-SHIM-SA-UNREGISTER saId=%u\n", sa_id);
    else
        sem_logf("HAPSIM-SHIM-FAIL reason=sa-unregister saId=%u rc=%d\n", sa_id, rc);
    return rc;
}

void *hapsim_sa_lookup(uint32_t sa_id)
{
    hapsim_sem_init();
    pthread_mutex_lock(&g_lock);
    void *stub = NULL;
    for (size_t i = 0; i < SA_MAX; i++) {
        if (g_sas[i].used && g_sas[i].id == sa_id) {
            stub = g_sas[i].stub;
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
    return stub;
}

size_t hapsim_sa_count(void)
{
    pthread_mutex_lock(&g_lock);
    size_t n = g_sa_count;
    pthread_mutex_unlock(&g_lock);
    return n;
}

static int sa_find_by_stub_locked(void *self, SaRec *out)
{
    for (size_t i = 0; i < SA_MAX; i++) {
        if (g_sas[i].used && g_sas[i].stub == self) {
            *out = g_sas[i];
            return 1;
        }
    }
    return 0;
}

static const char *result_token(int rc)
{
    switch (rc) {
    case HAPSIM_IPC_OK:
        return "ok";
    case HAPSIM_IPC_ERR_INVALID_PARCEL:
        return "invalid-parcel";
    case HAPSIM_IPC_ERR_INVALID_HANDLE:
        return "invalid-handle";
    case HAPSIM_IPC_ERR_UNIMPLEMENTED:
        return "unimplemented";
    case HAPSIM_IPC_ERR_UNKNOWN_OBJECT:
        return "unknown-object";
    default:
        return "error";
    }
}

int hapsim_sa_dispatch(void *self, uint32_t code, void *data, void *reply, void *option,
                       const char *via)
{
    if (data == NULL || reply == NULL || !hapsim_parcel_known(data) ||
        !hapsim_parcel_known(reply)) {
        sem_logf("HAPSIM-SHIM-DISPATCH via=%s self=%p code=%u result=invalid-parcel\n",
                 via != NULL ? via : "unknown", self, code);
        hapsim_trace_sa(0, "<bad-parcel>", code, HAPSIM_IPC_ERR_INVALID_PARCEL);
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    }
    SaRec rec;
    memset(&rec, 0, sizeof rec);
    pthread_mutex_lock(&g_lock);
    int found = sa_find_by_stub_locked(self, &rec);
    pthread_mutex_unlock(&g_lock);
    if (!found) {
        sem_logf("HAPSIM-SHIM-DISPATCH via=%s self=%p code=%u result=unknown-object\n",
                 via != NULL ? via : "unknown", self, code);
        hapsim_trace_sa(0, "<unknown>", code, HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
        return HAPSIM_IPC_ERR_UNKNOWN_OBJECT;
    }
    int rc;
    if (rec.handler == NULL) {
        rc = HAPSIM_IPC_ERR_UNIMPLEMENTED;
    } else {
        rc = rec.handler(rec.id, code, data, reply, option);
    }
    hapsim_trace_sa(rec.id, rec.name, code, rc);
    sem_logf("HAPSIM-SHIM-DISPATCH via=%s saId=%u name=%s code=%u result=%s rc=%d\n",
             via != NULL ? via : "unknown", rec.id, rec.name, code, result_token(rc), rc);
    return rc;
}

int hapsim_sa_dispatch_id(uint32_t sa_id, uint32_t code, void *data, void *reply, void *option,
                          const char *via)
{
    if (data == NULL || reply == NULL || !hapsim_parcel_known(data) ||
        !hapsim_parcel_known(reply)) {
        sem_logf("HAPSIM-SHIM-DISPATCH via=%s saId=%u code=%u result=invalid-parcel\n",
                 via != NULL ? via : "unknown", sa_id, code);
        hapsim_trace_sa(sa_id, "<bad-parcel>", code, HAPSIM_IPC_ERR_INVALID_PARCEL);
        return HAPSIM_IPC_ERR_INVALID_PARCEL;
    }
    SaRec rec;
    memset(&rec, 0, sizeof rec);
    int found = 0;
    pthread_mutex_lock(&g_lock);
    for (size_t i = 0; i < SA_MAX; i++) {
        if (g_sas[i].used && g_sas[i].id == sa_id) {
            rec = g_sas[i];
            found = 1;
            break;
        }
    }
    pthread_mutex_unlock(&g_lock);
    if (!found) {
        sem_logf("HAPSIM-SHIM-DISPATCH via=%s saId=%u code=%u result=unknown-object\n",
                 via != NULL ? via : "unknown", sa_id, code);
        hapsim_trace_sa(sa_id, "<unknown>", code, HAPSIM_IPC_ERR_UNKNOWN_OBJECT);
        return HAPSIM_IPC_ERR_UNKNOWN_OBJECT;
    }
    int rc;
    if (rec.handler == NULL) {
        rc = HAPSIM_IPC_ERR_UNIMPLEMENTED;
    } else {
        rc = rec.handler(rec.id, code, data, reply, option);
    }
    hapsim_trace_sa(rec.id, rec.name, code, rc);
    sem_logf("HAPSIM-SHIM-DISPATCH via=%s saId=%u name=%s code=%u result=%s rc=%d\n",
             via != NULL ? via : "unknown", rec.id, rec.name, code, result_token(rc), rc);
    return rc;
}

/* ---- synthetic identity ------------------------------------------------ */

uint64_t hapsim_identity_token(uid_t uid)
{
    /* Stable, reproducible, not random: the high word is the fixed "HAPS"
     * marker and the low word is the real uid.  pid/uid stay real, so an
     * identity is never confused with a kernel token. */
    return HAPSIM_TOKEN_PREFIX | (uint64_t)(uint32_t)uid;
}

/* ---- SA trace ---------------------------------------------------------- */

static int trace_parse(const char *spec, uint32_t sa_id)
{
    if (spec == NULL || spec[0] == '\0' || strcmp(spec, "off") == 0)
        return 0;
    if (strcmp(spec, "all") == 0)
        return 1;
    if (strncmp(spec, "saId=", 5) == 0)
        return (uint32_t)strtoul(spec + 5, NULL, 10) == sa_id;
    return (uint32_t)strtoul(spec, NULL, 10) == sa_id;
}

int hapsim_trace_sa_enabled(uint32_t sa_id)
{
    return trace_parse(getenv("HAPSIM_TRACE_SA"), sa_id);
}

/* One failure line per process, not one per trace call: a bad destination must
 * be visible in the instance log without flooding it. */
static int g_trace_open_failed;
static int g_trace_mode_failed;

static void trace_append_file(const char *path, const char *tsv)
{
    if (path == NULL || path[0] == '\0')
        return;
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC | O_NOFOLLOW | O_NONBLOCK,
                  0600);
    if (fd < 0) {
        if (!g_trace_open_failed) {
            g_trace_open_failed = 1;
            sem_logf("HAPSIM-SHIM-FAIL reason=trace-open-failed path=%s errno=%d\n", path,
                     errno);
        }
        return;
    }
    /* O_CREAT's mode only applies to a new file; an existing 0644 file would
     * otherwise stay 0644.  The documented 0600 is a contract, so enforce it
     * on every open and refuse to write if it cannot be enforced. */
    if (fchmod(fd, 0600) != 0) {
        if (!g_trace_mode_failed) {
            g_trace_mode_failed = 1;
            sem_logf("HAPSIM-SHIM-FAIL reason=trace-chmod-failed path=%s errno=%d\n", path,
                     errno);
        }
        close(fd);
        return;
    }
    struct stat st;
    if (fstat(fd, &st) == 0 && S_ISREG(st.st_mode))
        (void)!write(fd, tsv, strlen(tsv));
    close(fd);
}

void hapsim_trace_sa(uint32_t sa_id, const char *name, uint32_t code, int result)
{
    if (!hapsim_trace_sa_enabled(sa_id))
        return;
    if (name == NULL)
        name = "<unknown>";
    char line[512];
    int n = snprintf(line, sizeof line,
                     "HAPSIM-SA-TRACE saId=%u saName=%s command=%u result=%s layer=shim-native\n",
                     sa_id, name, code, result_token(result));
    if (n > 0 && (size_t)n < sizeof line)
        hapsim_sem_log(line);
    (void)!fprintf(stderr, "%s", line);
    char tsv[512];
    int t = snprintf(tsv, sizeof tsv, "%u\t%s\t%u\t%s\t%s\n", sa_id, name, code,
                     result_token(result), "shim-native");
    if (t > 0 && (size_t)t < sizeof tsv)
        trace_append_file(getenv("HAPSIM_TRACE_SA_FILE"), tsv);
}
