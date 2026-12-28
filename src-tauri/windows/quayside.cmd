@echo off
rem Runs Quayside's command line from a terminal: quayside status, quayside ps, quayside logs.
rem quayside.exe is a windowed program, which cmd waits for only when a script like this one
rem starts it, and QUAYSIDE_CLI tells it a terminal ran it. The installer puts this folder on
rem your PATH.
setlocal
set QUAYSIDE_CLI=1
"%~dp0..\quayside.exe" %*
exit /b %ERRORLEVEL%
