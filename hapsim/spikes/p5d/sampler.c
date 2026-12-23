/*
 * P5-D spike probe helper: sample the instruction pointer of a process that
 * spins while dlopen initializes a library.
 *
 * ITIMER_PROF + SIGPROF is process-directed.  The probe is single-threaded
 * except for this helper's watchdog, so the watchdog blocks SIGPROF and the
 * samples land on the thread that is actually burning CPU.  RIPs are
 * deduplicated in the handler; the watchdog resolves each unique address with
 * dladdr after its sleep (never inside the handler).
 *
 * Loaded explicitly by dlopen_now (LD_PRELOAD of an SDK-built .so segfaults
 * this image loader).  Spike-only, not part of the hapsim runtime.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <string.h>
#include <sys/syscall.h>
#include <sys/time.h>
#include <time.h>
#include <ucontext.h>
#include <unistd.h>

#define MAX_UNIQ 96

static volatile uintptr_t uniq_rip[MAX_UNIQ];
static volatile unsigned uniq_count[MAX_UNIQ];
static volatile int nuniq;
static volatile unsigned total_samples;

static void on_prof(int sig, siginfo_t *si, void *uctx)
{
    (void)sig;
    (void)si;
    ucontext_t *uc = uctx;
    uintptr_t rip = (uintptr_t)uc->uc_mcontext.gregs[REG_RIP];

    total_samples++;
    for (int i = 0; i < nuniq; i++) {
        if (uniq_rip[i] == rip) {
            uniq_count[i]++;
            return;
        }
    }
    if (nuniq < MAX_UNIQ) {
        uniq_rip[nuniq] = rip;
        uniq_count[nuniq] = 1;
        nuniq++;
    }
}

static void trace_stage(const char *s)
{
    (void)write(2, s, strlen(s));
}

static void *watchdog(void *arg)
{
    (void)arg;

    /* Keep the process-directed timer signal off this helper thread. */
    sigset_t set;
    sigemptyset(&set);
    sigaddset(&set, SIGPROF);
    pthread_sigmask(SIG_BLOCK, &set, NULL);
    trace_stage("SAMPLER-WATCH-START\n");

    struct timespec ts = { 3, 0 };
    while (nanosleep(&ts, &ts) != 0 && errno == EINTR)
        ;
    trace_stage("SAMPLER-WATCH-DUMP\n");

    int n = nuniq;
    char buf[8192];
    int off = 0;

    off += snprintf(buf + off, sizeof(buf) - off, "SAMPLER-N total=%u uniq=%d\n",
                    total_samples, n);
    for (int i = 0; i < n && off < (int)sizeof(buf) - 256; i++) {
        Dl_info di;
        uintptr_t rip = uniq_rip[i];
        unsigned long rel = 0;
        const char *lib = "?";
        const char *sym = "?";

        if (dladdr((void *)rip, &di) != 0) {
            if (di.dli_fbase != NULL)
                rel = (unsigned long)(rip - (uintptr_t)di.dli_fbase);
            if (di.dli_fname != NULL)
                lib = di.dli_fname;
            if (di.dli_sname != NULL)
                sym = di.dli_sname;
        }
        off += snprintf(buf + off, sizeof(buf) - off,
                        "SAMPLER-S count=%u %s+0x%lx %s\n",
                        uniq_count[i], lib, rel, sym);
    }
    (void)write(2, buf, (size_t)off);
    return NULL;
}

__attribute__((constructor)) static void sampler_start(void)
{
    struct sigaction sa;
    struct itimerval it;
    pthread_t t;

    memset(&sa, 0, sizeof(sa));
    sa.sa_sigaction = on_prof;
    sa.sa_flags = SA_SIGINFO | SA_RESTART;
    sigemptyset(&sa.sa_mask);
    trace_stage("SAMPLER-CTOR\n");
    sigaction(SIGPROF, &sa, NULL);

    it.it_interval.tv_sec = 0;
    it.it_interval.tv_usec = 10000;
    it.it_value = it.it_interval;
    setitimer(ITIMER_PROF, &it, NULL);
    trace_stage("SAMPLER-TIMER\n");

    if (pthread_create(&t, NULL, watchdog, NULL) == 0) {
        trace_stage("SAMPLER-THREAD\n");
        pthread_detach(t);
    }
}
