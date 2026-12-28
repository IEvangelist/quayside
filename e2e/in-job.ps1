# Runs a command in a Windows job object, then ends everything still in the job: what the command
# left running when it exited, or all of it at the deadline. Every process the command starts joins
# the job, including ones whose parent has exited, which a kill by process tree can't reach. A GitHub
# runner can't finish a step while any process holds the step's output, so one such process kept
# smoke steps running 45 minutes past their 10-minute timeout.
# Usage: ./e2e/in-job.ps1 -Minutes 9 -- node e2e/smoke.mjs --exe src-tauri/target/release/quayside.exe
# The -- keeps PowerShell from reading the command's own flags as this script's.
param(
    [Parameter(Mandatory)] [double] $Minutes,
    [Parameter(Mandatory, ValueFromRemainingArguments)] [string[]] $Command
)
$ErrorActionPreference = 'Stop'

Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;
using System.Text;

public sealed class InJob : IDisposable {
    [StructLayout(LayoutKind.Sequential)]
    struct BasicLimits {
        public long PerProcessUserTimeLimit, PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize, MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass, SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct ExtendedLimits {
        public BasicLimits Basic;
        public ulong ReadOperations, WriteOperations, OtherOperations, ReadBytes, WriteBytes, OtherBytes;
        public UIntPtr ProcessMemoryLimit, JobMemoryLimit, PeakProcessMemoryUsed, PeakJobMemoryUsed;
    }

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int cb;
        public string lpReserved, lpDesktop, lpTitle;
        public int dwX, dwY, dwXSize, dwYSize, dwXCountChars, dwYCountChars, dwFillAttribute, dwFlags;
        public short wShowWindow, cbReserved2;
        public IntPtr lpReserved2, hStdInput, hStdOutput, hStdError;
    }

    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInformation {
        public IntPtr hProcess, hThread;
        public int dwProcessId, dwThreadId;
    }

    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern IntPtr CreateJobObject(IntPtr attributes, string name);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool SetInformationJobObject(IntPtr job, int infoClass, ref ExtendedLimits info, int length);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool QueryInformationJobObject(IntPtr job, int infoClass, IntPtr info, int length, IntPtr returned);
    [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
    static extern bool CreateProcess(string application, StringBuilder commandLine, IntPtr processAttributes, IntPtr threadAttributes,
        bool inheritHandles, uint flags, IntPtr environment, string directory, ref StartupInfo startup, out ProcessInformation info);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint ResumeThread(IntPtr thread);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateProcess(IntPtr process, uint code);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool TerminateJobObject(IntPtr job, uint code);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr GetStdHandle(int which);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool CloseHandle(IntPtr handle);

    const int ExtendedLimitInformation = 9, BasicProcessIdList = 3;
    const uint KillOnJobClose = 0x2000, CreateSuspended = 0x4, UseStdHandles = 0x100;

    readonly IntPtr job, process;

    public InJob(string commandLine) {
        job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception();
        // Closing the job's last handle ends it too, should this process die first.
        var limits = new ExtendedLimits();
        limits.Basic.LimitFlags = KillOnJobClose;
        if (!SetInformationJobObject(job, ExtendedLimitInformation, ref limits, Marshal.SizeOf(limits))) throw new Win32Exception();
        var startup = new StartupInfo { dwFlags = (int)UseStdHandles, hStdInput = GetStdHandle(-10), hStdOutput = GetStdHandle(-11), hStdError = GetStdHandle(-12) };
        startup.cb = Marshal.SizeOf(startup);
        ProcessInformation info;
        // Suspended until it's in the job, so nothing it starts can escape it.
        if (!CreateProcess(null, new StringBuilder(commandLine), IntPtr.Zero, IntPtr.Zero, true, CreateSuspended, IntPtr.Zero, null, ref startup, out info)) throw new Win32Exception();
        process = info.hProcess;
        if (!AssignProcessToJobObject(job, process)) {
            var error = new Win32Exception();
            TerminateProcess(process, 1);
            throw error;
        }
        ResumeThread(info.hThread);
        CloseHandle(info.hThread);
    }

    /// <summary>Waits for the command itself to exit; false at the deadline.</summary>
    public bool Wait(int milliseconds) {
        return WaitForSingleObject(process, (uint)milliseconds) == 0;
    }

    public int ExitCode {
        get { uint code; return GetExitCodeProcess(process, out code) ? (int)code : -1; }
    }

    /// <summary>The processes still running in the job.</summary>
    public long[] Left() {
        const int most = 4096;
        var size = 8 + IntPtr.Size * most;
        var buffer = Marshal.AllocHGlobal(size);
        try {
            if (!QueryInformationJobObject(job, BasicProcessIdList, buffer, size, IntPtr.Zero)) return new long[0];
            var ids = new long[Marshal.ReadInt32(buffer, 4)];
            for (var i = 0; i < ids.Length; i++) ids[i] = Marshal.ReadIntPtr(buffer, 8 + i * IntPtr.Size).ToInt64();
            return ids;
        } finally {
            Marshal.FreeHGlobal(buffer);
        }
    }

    public void Dispose() {
        TerminateJobObject(job, 1);
        CloseHandle(process);
        CloseHandle(job);
    }
}
'@

$line = ($Command | ForEach-Object { if ($_ -match '[\s"]') { '"' + ($_ -replace '"', '\"') + '"' } else { $_ } }) -join ' '
$job = [InJob]::new($line)
try {
    $finished = $job.Wait([int]($Minutes * 60000))
    $code = if ($finished) { $job.ExitCode } else { 1 }
    $left = $job.Left() | ForEach-Object {
        $p = Get-Process -Id $_ -ErrorAction SilentlyContinue
        if ($p) { "$($p.ProcessName) ($_)" } else { "pid $_" }
    }
    if (-not $finished) { Write-Host "in-job: stopped after $Minutes minutes: $line" }
    if ($left) { Write-Host "in-job: ending what it left running: $($left -join ', ')" }
} finally {
    $job.Dispose()
}
exit $code
