- **FTPS trusts the system's certificates.** An FTPS connection now verifies
  the server against the system trust store as well as the bundled Mozilla
  roots, as termide's HTTP clients already did, so a server with a corporate
  or self-signed certificate the machine trusts connects instead of failing
  the TLS upgrade.
