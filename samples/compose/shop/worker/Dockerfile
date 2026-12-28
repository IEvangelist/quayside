# A stand-in worker: checks every 10 seconds that the database and the cache answer.
FROM busybox:1.37.0@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028
CMD ["sh", "-c", "while true; do nc -z -w 2 db 5432 && nc -z -w 2 cache 6379 && echo tick; sleep 10; done"]
