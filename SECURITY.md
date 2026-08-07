# Security policy

Security matters for `cgd` because the client handles Coragrid credentials,
communicates with an authenticated data service, writes local configuration,
and takes ownership of an interactive terminal. Please report suspected
vulnerabilities privately so they can be investigated before public
disclosure.

## Supported releases

`cgd` is currently an early alpha. Security fixes are provided on a
best-effort basis for the latest published alpha release.

| Release | Security support |
| --- | --- |
| Latest published `0.1.0-alpha.*` release | Best-effort security fixes |
| Older alpha releases | Upgrade to the latest alpha |
| Untagged source snapshots | Not supported as releases |

Security fixes may require upgrading to a newer alpha version. This table will
be replaced with an explicit supported-version matrix before a stable release.

## Report a vulnerability privately

Do not open a public issue, discussion, or pull request for a suspected
vulnerability.

1. Prefer GitHub's private vulnerability reporting for the public repository:
   <https://github.com/coragrid/cgd/security/advisories/new>.
2. If private vulnerability reporting is unavailable, email
   [contact@coragrid.com](mailto:contact@coragrid.com) with the subject
   `[SECURITY: cgd]`. Send only a non-sensitive summary in the first message
   and ask for a secure channel before sharing secrets, private data, or a
   detailed exploit.

Include, when possible:

- the affected `cgd` version and installation method;
- operating system and architecture;
- the security impact and affected trust boundary;
- minimal reproduction steps or a proof of concept using synthetic data;
- relevant logs with credentials, tokens, personal data, and internal URLs
  removed;
- whether the issue may affect the hosted Coragrid service; and
- any known mitigations or disclosure constraints.

Never send a live Coragrid API key, access token, credential-store export,
customer record, or source document. If a credential may have been disclosed,
revoke it immediately through the available Coragrid access channel and state
in the report that revocation was requested or completed.

## Security scope

Examples of relevant reports include:

- exposure or unsafe persistence of authentication material;
- authorization headers sent to an unintended host or redirect target;
- proxy, URL, or configuration behavior that crosses the documented trust
  boundary;
- command or output injection with a credible security impact;
- unsafe handling of terminal escape sequences or failure to restore terminal
  state with a security consequence;
- archive, installer, dependency, or release-integrity weaknesses;
- vulnerabilities in dependencies as they are used by `cgd`; and
- public API behavior that could expose data across accounts or entitlements.

The hosted Coragrid API and data infrastructure are not implemented in this
repository. Reports that appear to cross that boundary should still use the
private process above so they can be routed without public disclosure.

The following normally are not security vulnerabilities:

- feature requests or unsupported alpha behavior;
- expected invitation-only API access;
- public information already present in the repository or published crate;
- missing hardening that has no demonstrated impact; and
- attacks requiring a user to install a deliberately modified, untrusted
  `cgd` binary.

When uncertain, report privately and explain the suspected impact.

## Coordinated handling

Coragrid will review a private report, establish whether it affects the client,
the hosted service, or both, and coordinate remediation and disclosure with the
reporter where practical. During early alpha there is no guaranteed response
or remediation SLA.

Please allow time for triage and do not publish the report, exploit details, or
an advisory before a coordinated disclosure date is agreed. A fix may be
released as a new alpha and older affected versions may remain available in
public package archives.

## Research guidelines

Security research must remain lawful and minimize harm:

- use your own account, credentials, and synthetic data;
- do not access, retain, alter, or disclose another user's data;
- do not perform denial-of-service testing or automated load testing against
  Coragrid services;
- do not use social engineering, physical attacks, or credential theft;
- stop testing if you encounter customer data or an unexpected authorization
  boundary; and
- preserve enough evidence to explain the issue without collecting unrelated
  data.

No bug-bounty program or monetary reward is offered by this policy. It also
does not grant access to Coragrid systems or waive applicable law, service
terms, or data-use restrictions.

For non-security feedback, follow [CONTRIBUTING.md](CONTRIBUTING.md).
