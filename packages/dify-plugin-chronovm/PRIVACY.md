# Privacy policy: ChronoVM plugin for Dify

Last updated: 2027-01-01

**Data the plugin stores:** none. It keeps no database, writes no files and logs no user data.

**Data sent to a third party:** each tool call sends an HTTPS request to the ChronoVM API (`https://chronovm.com` or your configured base URL) with:

- your ChronoVM API key, in the `Authorization` header
- the tool parameters: command text, sandbox IDs, checkpoint names, vCPU and memory counts

The shell commands, code, and output stay in the ChronoVM microVM memory and are not persisted by the plugin. Prompts, conversation content and Dify user identifiers are not sent.

As with any web request, ChronoVM also receives the IP address of the server that runs the plugin. ChronoVM handles requests under its own privacy policy: https://chronovm.com/privacy

**API key:** your Dify instance stores the key as a plugin credential.

**Contact:** support@chronovm.com