# Security Policy

## Supported versions

Security fixes are made for the latest release.

## Reporting a vulnerability

Please do not open a public issue for security problems. Report them privately through GitHub: on the repository page, open **Security → Report a vulnerability**.

Include the affected version, a description of the issue and steps to reproduce it. We will acknowledge the report, investigate and coordinate a fix and disclosure with you.

Areas of particular interest:

- the native messaging host and the named pipe between the extension, host and app;
- handling of URLs, file names and paths received from web pages or the browser;
- storage of site logins and proxy credentials.
