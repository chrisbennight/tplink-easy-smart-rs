# Account replacement

The [reference client](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/client.ts)
uses a dedicated operation 3 bundle in `setCredentials`. Its
[record definitions](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/src/types.ts)
supply these hexadecimal identifiers. The [project](https://github.com/1-TB/TPLinkSwitchLibrary/blob/c008d8100134a0c8f4446c12b552d6893cd2df2c/README.md)
reports TL-SG1024DE V7.0 firmware 1.0.0 Build 20230616 Rel.34205.
The account operation itself still needs hardware verification.

Refresh the session token first. Send these four records once, in order,
each with UTF-8 bytes and a trailing NUL included in the record length.

| Type | Value |
|---|---|
| 0200 | Current username |
| 0201 | Current password |
| 0202 | New username |
| 0203 | New password |

This bundle replaces the usual [session fields](transport.md#static-sessions-and-verified-changes).
In particular, 0202 changes meaning. Never append it to an ordinary settings
change. The Rust `account::Replacement` builder borrows the current and new
fields from the caller. It requires nonempty UTF-8 replacement fields that
fit their record lengths. Check the target's account policy and total packet
size separately. Keep both sets of inputs and packet bytes out of logs.

Expect a matching operation 4 acknowledgement. Confirm the effect with
a fresh session using the new account before relying on it. Arrange local
recovery in advance. A lost reply or failed verification leaves the outcome
uncertain. Never automatically resend the change or alternate credentials.
