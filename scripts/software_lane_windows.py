"""Native Windows suspended creation, Job Object ownership and bounded reaping.

The process cannot run before assignment to a kill-on-close Job Object. Neither
process discovery nor taskkill is used; closing this job can affect only descendants
of this invocation. This module is imported only by the canonical build producer.
"""
from __future__ import annotations

import ctypes
from ctypes import wintypes
import os
import subprocess
import time


def run(argv, cwd, env, stdout, stderr, timeout_seconds, *, outcome=None):
    if os.name != "nt":
        raise RuntimeError("native Windows process owner requires Windows")
    import msvcrt
    kernel = ctypes.WinDLL("kernel32", use_last_error=True)
    SIZE_T = ctypes.c_size_t
    ULONG_PTR = ctypes.c_size_t

    class STARTUPINFO(ctypes.Structure):
        _fields_ = [("cb", wintypes.DWORD), ("lpReserved", wintypes.LPWSTR), ("lpDesktop", wintypes.LPWSTR), ("lpTitle", wintypes.LPWSTR), ("dwX", wintypes.DWORD), ("dwY", wintypes.DWORD), ("dwXSize", wintypes.DWORD), ("dwYSize", wintypes.DWORD), ("dwXCountChars", wintypes.DWORD), ("dwYCountChars", wintypes.DWORD), ("dwFillAttribute", wintypes.DWORD), ("dwFlags", wintypes.DWORD), ("wShowWindow", wintypes.WORD), ("cbReserved2", wintypes.WORD), ("lpReserved2", ctypes.POINTER(ctypes.c_byte)), ("hStdInput", wintypes.HANDLE), ("hStdOutput", wintypes.HANDLE), ("hStdError", wintypes.HANDLE)]

    class STARTUPINFOEX(ctypes.Structure):
        _fields_ = [("StartupInfo", STARTUPINFO), ("lpAttributeList", ctypes.c_void_p)]

    class PROCESS_INFORMATION(ctypes.Structure):
        _fields_ = [("hProcess", wintypes.HANDLE), ("hThread", wintypes.HANDLE), ("dwProcessId", wintypes.DWORD), ("dwThreadId", wintypes.DWORD)]

    class BASIC_LIMIT(ctypes.Structure):
        _fields_ = [("PerProcessUserTimeLimit", ctypes.c_int64), ("PerJobUserTimeLimit", ctypes.c_int64), ("LimitFlags", wintypes.DWORD), ("MinimumWorkingSetSize", SIZE_T), ("MaximumWorkingSetSize", SIZE_T), ("ActiveProcessLimit", wintypes.DWORD), ("Affinity", ULONG_PTR), ("PriorityClass", wintypes.DWORD), ("SchedulingClass", wintypes.DWORD)]

    class IO_COUNTERS(ctypes.Structure):
        _fields_ = [(name, ctypes.c_uint64) for name in ("ReadOperationCount", "WriteOperationCount", "OtherOperationCount", "ReadTransferCount", "WriteTransferCount", "OtherTransferCount")]

    class EXTENDED_LIMIT(ctypes.Structure):
        _fields_ = [("BasicLimitInformation", BASIC_LIMIT), ("IoInfo", IO_COUNTERS), ("ProcessMemoryLimit", SIZE_T), ("JobMemoryLimit", SIZE_T), ("PeakProcessMemoryUsed", SIZE_T), ("PeakJobMemoryUsed", SIZE_T)]

    kernel.CreateJobObjectW.argtypes = [ctypes.c_void_p, wintypes.LPCWSTR]
    kernel.CreateJobObjectW.restype = wintypes.HANDLE
    kernel.SetInformationJobObject.argtypes = [wintypes.HANDLE, ctypes.c_int, ctypes.c_void_p, wintypes.DWORD]
    kernel.SetInformationJobObject.restype = wintypes.BOOL
    kernel.CreateProcessW.argtypes = [wintypes.LPCWSTR, wintypes.LPWSTR, ctypes.c_void_p, ctypes.c_void_p, wintypes.BOOL, wintypes.DWORD, ctypes.c_void_p, wintypes.LPCWSTR, ctypes.POINTER(STARTUPINFOEX), ctypes.POINTER(PROCESS_INFORMATION)]
    kernel.CreateProcessW.restype = wintypes.BOOL
    kernel.AssignProcessToJobObject.argtypes = [wintypes.HANDLE, wintypes.HANDLE]
    kernel.AssignProcessToJobObject.restype = wintypes.BOOL
    kernel.ResumeThread.argtypes = [wintypes.HANDLE]
    kernel.ResumeThread.restype = wintypes.DWORD
    kernel.WaitForSingleObject.argtypes = [wintypes.HANDLE, wintypes.DWORD]
    kernel.WaitForSingleObject.restype = wintypes.DWORD
    kernel.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
    kernel.GetExitCodeProcess.restype = wintypes.BOOL
    kernel.TerminateJobObject.argtypes = [wintypes.HANDLE, wintypes.UINT]
    kernel.TerminateJobObject.restype = wintypes.BOOL
    kernel.TerminateProcess.argtypes = [wintypes.HANDLE, wintypes.UINT]
    kernel.TerminateProcess.restype = wintypes.BOOL
    kernel.CloseHandle.argtypes = [wintypes.HANDLE]
    kernel.CloseHandle.restype = wintypes.BOOL
    kernel.InitializeProcThreadAttributeList.argtypes = [ctypes.c_void_p, wintypes.DWORD, wintypes.DWORD, ctypes.POINTER(SIZE_T)]
    kernel.InitializeProcThreadAttributeList.restype = wintypes.BOOL
    kernel.UpdateProcThreadAttribute.argtypes = [ctypes.c_void_p, wintypes.DWORD, SIZE_T, ctypes.c_void_p, SIZE_T, ctypes.c_void_p, ctypes.POINTER(SIZE_T)]
    kernel.UpdateProcThreadAttribute.restype = wintypes.BOOL
    kernel.DeleteProcThreadAttributeList.argtypes = [ctypes.c_void_p]
    kernel.DeleteProcThreadAttributeList.restype = None
    kernel.GetCurrentProcess.argtypes = []
    kernel.GetCurrentProcess.restype = wintypes.HANDLE
    kernel.DuplicateHandle.argtypes = [wintypes.HANDLE, wintypes.HANDLE, wintypes.HANDLE, ctypes.POINTER(wintypes.HANDLE), wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
    kernel.DuplicateHandle.restype = wintypes.BOOL

    def checked(result):
        if not result:
            raise ctypes.WinError(ctypes.get_last_error())
        return result

    job = checked(kernel.CreateJobObjectW(None, None))
    process = PROCESS_INFORMATION()
    assigned = False
    outcome = {} if outcome is None else outcome
    try:
        limits = EXTENDED_LIMIT()
        limits.BasicLimitInformation.LimitFlags = 0x2000  # JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        checked(kernel.SetInformationJobObject(job, 9, ctypes.byref(limits), ctypes.sizeof(limits)))
        with open(os.devnull, "rb") as stdin:
            # Duplicate only our streams. Never toggle caller-owned handles or
            # inherit ambient host authority, even when it is inheritable.
            handles = []
            attributes = None
            initialized = False
            try:
                current = kernel.GetCurrentProcess()
                for stream in (stdin, stdout, stderr):
                    duplicate = wintypes.HANDLE()
                    checked(kernel.DuplicateHandle(current, msvcrt.get_osfhandle(stream.fileno()), current, ctypes.byref(duplicate), 0, True, 2))  # DUPLICATE_SAME_ACCESS
                    handles.append(duplicate.value)
                size = SIZE_T()
                kernel.InitializeProcThreadAttributeList(None, 1, 0, ctypes.byref(size))
                if ctypes.get_last_error() != 122 or size.value == 0:  # ERROR_INSUFFICIENT_BUFFER
                    raise ctypes.WinError(ctypes.get_last_error())
                attributes = ctypes.create_string_buffer(size.value)
                checked(kernel.InitializeProcThreadAttributeList(attributes, 1, 0, ctypes.byref(size)))
                initialized = True
                handle_list = (wintypes.HANDLE * len(handles))(*handles)
                checked(kernel.UpdateProcThreadAttribute(attributes, 0, 0x20002, handle_list, ctypes.sizeof(handle_list), None, None))  # PROC_THREAD_ATTRIBUTE_HANDLE_LIST
                startup = STARTUPINFOEX()
                startup.StartupInfo.cb = ctypes.sizeof(startup)
                startup.StartupInfo.dwFlags = 0x100  # STARTF_USESTDHANDLES
                startup.StartupInfo.hStdInput, startup.StartupInfo.hStdOutput, startup.StartupInfo.hStdError = handles
                startup.lpAttributeList = ctypes.cast(attributes, ctypes.c_void_p)
                command = ctypes.create_unicode_buffer(subprocess.list2cmdline([str(item) for item in argv]))
                environment = ctypes.create_unicode_buffer("\0".join(f"{key}={value}" for key, value in sorted(env.items(), key=lambda row: row[0].upper())) + "\0\0")
                # SUSPENDED | UNICODE_ENVIRONMENT | NEW_PROCESS_GROUP | EXTENDED_STARTUPINFO_PRESENT
                checked(kernel.CreateProcessW(str(argv[0]), command, None, None, True, 0x4 | 0x400 | 0x200 | 0x80000, environment, str(cwd), ctypes.byref(startup), ctypes.byref(process)))
                outcome.update(pid=int(process.dwProcessId), exit_code=None, timed_out=False)
            finally:
                if initialized:
                    kernel.DeleteProcThreadAttributeList(attributes)
                for handle in handles:
                    kernel.CloseHandle(handle)
        checked(kernel.AssignProcessToJobObject(job, process.hProcess))
        assigned = True
        if kernel.ResumeThread(process.hThread) == 0xFFFFFFFF:
            raise ctypes.WinError(ctypes.get_last_error())
        deadline = time.monotonic() + timeout_seconds
        timed_out = False
        exceeded = False
        while True:
            status = kernel.WaitForSingleObject(process.hProcess, 100)
            if status not in (0, 258):  # WAIT_OBJECT_0 / WAIT_TIMEOUT
                raise ctypes.WinError(ctypes.get_last_error())
            if status == 0:
                break
            exceeded = os.fstat(stdout.fileno()).st_size + os.fstat(stderr.fileno()).st_size > 64 * 1024 * 1024
            timed_out = time.monotonic() >= deadline
            if exceeded or timed_out:
                break
        outcome["timed_out"] = timed_out
        if timed_out or exceeded:
            checked(kernel.TerminateJobObject(job, 1))
            if kernel.WaitForSingleObject(process.hProcess, 5000) != 0:
                raise RuntimeError("owned Windows build did not reap after Job Object termination")
        code = wintypes.DWORD()
        checked(kernel.GetExitCodeProcess(process.hProcess, ctypes.byref(code)))
        outcome.update(exit_code=int(code.value), timed_out=timed_out)
        if exceeded:
            raise RuntimeError("owned Windows output exceeds bound")
        return outcome
    finally:
        try:
            if process.hProcess:
                if not outcome:
                    outcome.update(pid=int(process.dwProcessId), exit_code=None, timed_out=False)
                if assigned:
                    checked(kernel.TerminateJobObject(job, 1))
                else:
                    # Still suspended and not yet assigned: terminate only this handle.
                    checked(kernel.TerminateProcess(process.hProcess, 1))
                if kernel.WaitForSingleObject(process.hProcess, 5000) != 0:
                    raise RuntimeError("owned Windows process did not reap during cleanup")
                code = wintypes.DWORD()
                checked(kernel.GetExitCodeProcess(process.hProcess, ctypes.byref(code)))
                outcome["exit_code"] = int(code.value)
        finally:
            if process.hThread:
                kernel.CloseHandle(process.hThread)
            if process.hProcess:
                kernel.CloseHandle(process.hProcess)
            kernel.CloseHandle(job)
