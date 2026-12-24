#include <Python.h>
#include <stdio.h>
#include <stdlib.h>

/* libsaganak_python.so <stdlib.zip> <modules dir> <script> [args...] */

static void check(PyStatus status) {
    if (PyStatus_Exception(status)) Py_ExitStatusException(status);
}

static void add_path(PyConfig *config, const char *path) {
    wchar_t *wide = Py_DecodeLocale(path, NULL);
    if (!wide) exit(70);
    check(PyWideStringList_Append(&config->module_search_paths, wide));
    PyMem_RawFree(wide);
}

int main(int argc, char **argv) {
    if (argc < 4) {
        fputs("usage: stdlib modules script [args]\n", stderr);
        return 64;
    }
    PyPreConfig pre;
    PyPreConfig_InitIsolatedConfig(&pre);
    pre.utf8_mode = 1;
    check(Py_PreInitialize(&pre));

    PyConfig config;
    PyConfig_InitIsolatedConfig(&config);
    config.parse_argv = 0;
    config.site_import = 0;
    config.write_bytecode = 0;
    config.buffered_stdio = 0;
    /* Makes Python ignore SIGPIPE; without it a dropped connection ends the process. */
    config.install_signal_handlers = 1;
    /* Python on Android sends output to the system log unless it has an executable. */
    check(PyConfig_SetBytesString(&config, &config.executable, argv[0]));
    check(PyConfig_SetBytesString(&config, &config.program_name, argv[0]));
    check(PyConfig_SetBytesString(&config, &config.home, argv[2]));
    check(PyConfig_SetBytesString(&config, &config.run_filename, argv[3]));
    check(PyConfig_SetBytesArgv(&config, argc - 3, argv + 3));
    config.module_search_paths_set = 1;
    add_path(&config, argv[1]);
    add_path(&config, argv[2]);
    check(Py_InitializeFromConfig(&config));
    PyConfig_Clear(&config);
    return Py_RunMain();
}
