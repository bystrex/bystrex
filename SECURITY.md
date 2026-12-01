# Security

Security is a priority for Bystrex.

## Reporting a vulnerability

Do not open a public issue. Send a private report through GitHub: the **Security** tab → **Report a vulnerability** ([direct link](https://github.com/bystrex/bystrex/security/advisories/new)).

Include in the report:

- the version or commit;
- what can be done and with which rights (anonymous, editor, API key, administrator);
- reproduction steps, ideally HTTP requests or a test;
- how you assess the impact.

Do not attach real users' or customers' personal data. Synthetic data is enough.

## What happens next

- We confirm receipt within 3 business days.
- We send an assessment and a fix plan within 10 business days.
- The fix ships together with a test that reproduces the attack. Disclosure happens after the fix is released, by agreement with the reporter. We credit the reporter in the fix description unless they object.

## Supported versions

Fixes land in the `main` branch and in the latest release.

## What is not a vulnerability

- An administrator's actions within their rights: an administrator may write raw HTML and template code.
- Site and module code that the site owner installed: plugins run in a sandbox, but trusting a module is the owner's decision.
- Attacks that need access to the server or to the site folder.
- Denial of service by traffic volume. Bystrex has rate limits, but DDoS protection belongs to the network in front of the server.

If in doubt, send the report anyway.
