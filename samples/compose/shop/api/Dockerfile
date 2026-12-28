# A stand-in API: BusyBox's httpd serving ./www on port 3000, with /health for the health check.
FROM busybox:1.37.0@sha256:5b0da975d434fb4475a57a353c505122dffbe8b066b7414a3a4391e20bc41028
COPY www /www
EXPOSE 3000
CMD ["httpd", "-f", "-p", "3000", "-h", "/www"]
