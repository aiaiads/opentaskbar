#define UNICODE
#define _UNICODE
#include <windows.h>
#include <shellapi.h>
#include <wchar.h>
#include <stdlib.h>

#define UPDATER_PATH_CAP 2048
#define GRACEFUL_WAIT_MS 12000
#define FORCE_WAIT_MS    3000
#define SWAP_RETRIES     25
#define SWAP_SLEEP_MS    200

typedef struct {
    DWORD pid;
} CloseEnumCtx;

static BOOL CALLBACK ClosePidWindowsProc(HWND hwnd, LPARAM lParam) {
    CloseEnumCtx *ctx = (CloseEnumCtx *)lParam;
    DWORD wpid = 0;
    GetWindowThreadProcessId(hwnd, &wpid);
    if (wpid == ctx->pid) {
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    return TRUE;
}

static void CloseAndWaitPid(DWORD pid) {
    if (pid == 0 || pid == GetCurrentProcessId()) {
        return;
    }
    HANDLE hProc = OpenProcess(SYNCHRONIZE | PROCESS_TERMINATE, FALSE, pid);
    if (!hProc) {
        return;
    }
    CloseEnumCtx ctx;
    ctx.pid = pid;
    EnumWindows(ClosePidWindowsProc, (LPARAM)&ctx);

    DWORD wait = WaitForSingleObject(hProc, GRACEFUL_WAIT_MS);
    if (wait == WAIT_TIMEOUT) {
        TerminateProcess(hProc, 0);
        WaitForSingleObject(hProc, FORCE_WAIT_MS);
    }
    CloseHandle(hProc);
}

static BOOL IsPeFile(LPCWSTR path) {
    HANDLE hFile = CreateFileW(
        path,
        GENERIC_READ,
        FILE_SHARE_READ,
        NULL,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL,
        NULL
    );
    if (hFile == INVALID_HANDLE_VALUE) {
        return FALSE;
    }
    BYTE header[2] = {0, 0};
    DWORD read = 0;
    BOOL ok = ReadFile(hFile, header, 2, &read, NULL) && read == 2 && header[0] == 'M' && header[1] == 'Z';
    CloseHandle(hFile);
    return ok;
}

static BOOL LaunchExecutable(LPCWSTR exePath) {
    WCHAR dir[UPDATER_PATH_CAP];
    wcsncpy_s(dir, UPDATER_PATH_CAP, exePath, _TRUNCATE);
    WCHAR *lastSlash = wcsrchr(dir, L'\\');
    if (lastSlash) {
        *lastSlash = L'\0';
    }
    STARTUPINFOW si;
    PROCESS_INFORMATION pi;
    ZeroMemory(&si, sizeof(si));
    ZeroMemory(&pi, sizeof(pi));
    si.cb = sizeof(si);
    BOOL ok = CreateProcessW(
        exePath,
        NULL,
        NULL,
        NULL,
        FALSE,
        DETACHED_PROCESS,
        NULL,
        lastSlash ? dir : NULL,
        &si,
        &pi
    );
    if (ok) {
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
    }
    return ok;
}

int WINAPI wWinMain(HINSTANCE hInstance, HINSTANCE hPrevInstance, LPWSTR lpCmdLine, int nCmdShow) {
    (void)hInstance;
    (void)hPrevInstance;
    (void)lpCmdLine;
    (void)nCmdShow;

    int argc = 0;
    LPWSTR *argv = CommandLineToArgvW(GetCommandLineW(), &argc);
    if (!argv) {
        return 1;
    }

    DWORD dockPid = 0;
    DWORD settingsPid = 0;
    LPCWSTR srcPath = NULL;
    LPCWSTR dstPath = NULL;

    for (int i = 1; i < argc; i++) {
        if (wcsncmp(argv[i], L"--pid=", 6) == 0) {
            dockPid = (DWORD)wcstoul(argv[i] + 6, NULL, 10);
        } else if (wcsncmp(argv[i], L"--settings-pid=", 15) == 0) {
            settingsPid = (DWORD)wcstoul(argv[i] + 15, NULL, 10);
        } else if (wcsncmp(argv[i], L"--src=", 6) == 0) {
            srcPath = argv[i] + 6;
        } else if (wcsncmp(argv[i], L"--dst=", 6) == 0) {
            dstPath = argv[i] + 6;
        }
    }

    if (!srcPath || !dstPath || srcPath[0] == L'\0' || dstPath[0] == L'\0') {
        LocalFree(argv);
        return 2;
    }

    if (!IsPeFile(srcPath)) {
        LocalFree(argv);
        return 3;
    }

    // Close Settings first (if open), then gracefully close the running dock so
    // it restores Explorer's taskbar cleanly and signals the watchdog clean-exit.
    if (settingsPid != 0) {
        CloseAndWaitPid(settingsPid);
    }
    if (dockPid != 0) {
        CloseAndWaitPid(dockPid);
    }
    Sleep(200);

    WCHAR bakPath[UPDATER_PATH_CAP];
    if (_snwprintf_s(bakPath, UPDATER_PATH_CAP, _TRUNCATE, L"%s.bak", dstPath) < 0) {
        LocalFree(argv);
        return 4;
    }

    DeleteFileW(bakPath);
    BOOL backedUp = FALSE;
    for (int attempt = 0; attempt < SWAP_RETRIES; attempt++) {
        if (MoveFileExW(dstPath, bakPath, MOVEFILE_REPLACE_EXISTING)) {
            backedUp = TRUE;
            break;
        }
        if (GetLastError() == ERROR_FILE_NOT_FOUND) {
            break;
        }
        Sleep(SWAP_SLEEP_MS);
    }

    BOOL copied = FALSE;
    for (int attempt = 0; attempt < SWAP_RETRIES; attempt++) {
        if (CopyFileW(srcPath, dstPath, FALSE)) {
            copied = TRUE;
            break;
        }
        Sleep(SWAP_SLEEP_MS);
    }

    if (!copied) {
        if (backedUp) {
            MoveFileExW(bakPath, dstPath, MOVEFILE_REPLACE_EXISTING);
            LaunchExecutable(dstPath);
        }
        LocalFree(argv);
        return 5;
    }

    if (!LaunchExecutable(dstPath)) {
        if (backedUp) {
            MoveFileExW(bakPath, dstPath, MOVEFILE_REPLACE_EXISTING);
            LaunchExecutable(dstPath);
        }
        LocalFree(argv);
        return 6;
    }

    // Best-effort cleanup of backup and staged payload.
    if (backedUp) {
        DeleteFileW(bakPath);
    }
    DeleteFileW(srcPath);
    LocalFree(argv);
    return 0;
}
