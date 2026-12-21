/*
 * P0.6 spike: can a runtime library from the emulator image be loaded into
 * a plain Linux process with the image's musl loader and library closure?
 *
 *   dlopen-probe <lib.so> [symbol]
 *
 * Prints DLOPEN-OK/FAIL, then the address of [symbol] (mangled name).
 * Exit: 0 loaded, 1 dlopen failed, 2 usage.  A crash in a library
 * constructor is reported by the shell (SIGSEGV/SIGABRT), not here.
 */
#include <dlfcn.h>
#include <stdio.h>

int main(int argc, char **argv) {
  if (argc < 2) {
    fprintf(stderr, "usage: %s <lib.so> [symbol]\n", argv[0]);
    return 2;
  }
  void *h = dlopen(argv[1], RTLD_LAZY | RTLD_GLOBAL);
  if (!h) {
    printf("DLOPEN-FAIL %s\n", dlerror());
    return 1;
  }
  printf("DLOPEN-OK %s\n", argv[1]);
  if (argc > 2)
    printf("symbol %s = %p\n", argv[2], dlsym(h, argv[2]));
  return 0;
}
