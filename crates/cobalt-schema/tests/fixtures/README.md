# Fixtures

- `WideWorldImporters-Full.zip` and `WideWorldImportersDW-Full.zip`: one database each, both ways.
  `model.xml` is the one in Microsoft's `.bacpac`; `catalog.json` is what `catalog::queries` answered
  on the matching `.bak`, restored to SQL Server 2022. The databases are samples from
  [microsoft/sql-server-samples](https://github.com/microsoft/sql-server-samples), copyright
  Microsoft Corporation, under the MIT licence.
- `features.sql` and `features.json`: the less common parts of a schema, and the catalog's answers
  for the database that script makes.

To make them again, see `docs/design/schema_model.md`.
