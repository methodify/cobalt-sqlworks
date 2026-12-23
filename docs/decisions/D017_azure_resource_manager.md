# D017 — Azure Resource Manager: browse to connect, and one write

**Status:** decided by Claude while building w-908e, 2026-12-23. Not yet tried against Azure itself ·
**Revisit when:** someone needs managed instances, sovereign clouds, or subscriptions in another tenant

## Decision

`cobalt-fabric::arm` reads subscriptions, `Microsoft.Sql` servers, and databases from
`management.azure.com`. The token goes to that host only, also when a page of results links to the
next one. `cobalt-workbench::azure` keeps its own account link, as the Fabric panel does: it borrows a
signed-in connection's account when that works silently, and opens a browser only from a click.

Cobalt makes one change in Azure: a firewall rule for the single address the server refused, read
from error 40615. It needs a click on **Add firewall rule**; Enter does nothing. The rule is named after
the address (`Cobalt_203-0-113-7`), so adding it again changes nothing. Cobalt never removes rules.
Dashboard tiles, which connect by themselves, never ask.

## Consequences

- The app registration needs the delegated permission **Azure Service Management >
  user_impersonation**. Adding a rule also needs an Azure role that may write firewall rules, such as
  SQL Security Manager. Without either, Azure's own message is shown.
- Listed: Azure SQL Database servers. Not listed: managed instances, Synapse workspaces' own
  endpoints, and subscriptions outside the sign-in's tenant.
- Azure can take up to five minutes to apply a rule. If the server refuses again within that time, the
  prompt offers **Connect** instead of a second rule.
