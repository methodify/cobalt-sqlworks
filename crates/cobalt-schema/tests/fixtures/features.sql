-- The less common parts of a schema, for `tests/features.rs`. See docs/design/schema_model.md.
CREATE DATABASE cobalt_features;
GO
ALTER DATABASE cobalt_features SET READ_COMMITTED_SNAPSHOT ON;
ALTER DATABASE cobalt_features ADD FILEGROUP [Slow];
ALTER DATABASE cobalt_features ADD FILE (NAME = slow1, FILENAME = '/var/opt/mssql/data/cobalt_features_slow1.ndf', SIZE = 8MB) TO FILEGROUP [Slow];
GO
USE cobalt_features;
GO
CREATE SCHEMA s AUTHORIZATION dbo;
GO
CREATE TYPE s.Code FROM varchar(12) NOT NULL;
GO
CREATE TYPE s.Lines AS TABLE (id int NOT NULL PRIMARY KEY, code s.Code, qty int NOT NULL DEFAULT (1) CHECK (qty > 0), UNIQUE (qty, id DESC), INDEX IX_code NONCLUSTERED (code));
GO
CREATE XML SCHEMA COLLECTION s.Notes AS N'<xsd:schema xmlns:xsd="http://www.w3.org/2001/XMLSchema"><xsd:element name="note" type="xsd:string" /></xsd:schema>';
GO
CREATE SEQUENCE s.Ids AS decimal(20, 0) START WITH 100 INCREMENT BY -5 MINVALUE 0 MAXVALUE 1000 CYCLE CACHE 50;
GO
CREATE SEQUENCE s.Plain AS int START WITH 1 NO CACHE;
GO
CREATE PARTITION FUNCTION ByYear (datetime2(0)) AS RANGE RIGHT FOR VALUES ('2024-01-01', '2025-01-01T06:30:00');
GO
CREATE PARTITION SCHEME Years AS PARTITION ByYear TO ([PRIMARY], [Slow], [PRIMARY]);
GO
SET QUOTED_IDENTIFIER ON; SET ANSI_NULLS ON;
GO
CREATE TABLE s.Parent (
  id int IDENTITY(10, 5) NOT FOR REPLICATION PRIMARY KEY,
  code s.Code,
  guid uniqueidentifier ROWGUIDCOL DEFAULT (newsequentialid()),
  name nvarchar(40) COLLATE Latin1_General_BIN2 NOT NULL CONSTRAINT UQ_Parent_name UNIQUE WITH (FILLFACTOR = 80, PAD_INDEX = ON),
  rare int SPARSE NULL,
  secret varchar(20) MASKED WITH (FUNCTION = 'partial(1,"x",1)') NULL,
  note xml(DOCUMENT s.Notes) NULL,
  total AS (id * 2) PERSISTED NOT NULL,
  upper_name AS (UPPER(name)),
  amount float(24) NULL, ratio float NULL, big decimal(38, 10) NULL, stamp rowversion,
  CHECK (id > 0),
  CONSTRAINT CK_Parent_rare CHECK NOT FOR REPLICATION (rare IS NULL OR rare > (0))
);
CREATE INDEX IX_Parent_rare ON s.Parent (rare DESC, name) INCLUDE (amount, ratio) WHERE rare IS NOT NULL;
CREATE UNIQUE INDEX IX_Parent_code ON s.Parent (code) WITH (IGNORE_DUP_KEY = ON, STATISTICS_NORECOMPUTE = ON, ALLOW_PAGE_LOCKS = OFF) ON [Slow];
CREATE INDEX IX_Parent_off ON s.Parent (amount);
ALTER INDEX IX_Parent_off ON s.Parent DISABLE;
CREATE PRIMARY XML INDEX PX_Parent_note ON s.Parent (note);
CREATE XML INDEX PX_Parent_note_path ON s.Parent (note) USING XML INDEX PX_Parent_note FOR PATH;
GO
CREATE TABLE s.Child (
  id int NOT NULL, at datetime2(0) NOT NULL, parent int NULL, other int NULL,
  CONSTRAINT FK_Child_Parent FOREIGN KEY (parent) REFERENCES s.Parent (id) ON DELETE CASCADE ON UPDATE NO ACTION,
  CONSTRAINT FK_Child_Other FOREIGN KEY (other) REFERENCES s.Parent (id) NOT FOR REPLICATION
) ON Years (at);
ALTER TABLE s.Child NOCHECK CONSTRAINT FK_Child_Other;
CREATE NONCLUSTERED COLUMNSTORE INDEX NCCX_Child ON s.Child (parent, other, at);
CREATE TABLE s.Heap (a int, b varbinary(max), c text) ON [Slow] TEXTIMAGE_ON [Slow] WITH (DATA_COMPRESSION = ROW);
CREATE TABLE s.Versioned (id int NOT NULL CONSTRAINT PK_Versioned PRIMARY KEY WITH (DATA_COMPRESSION = PAGE), v int,
  since datetime2 GENERATED ALWAYS AS ROW START HIDDEN NOT NULL, until datetime2 GENERATED ALWAYS AS ROW END HIDDEN NOT NULL, PERIOD FOR SYSTEM_TIME (since, until))
  WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = s.VersionedHistory));
GO
CREATE VIEW s.Totals WITH SCHEMABINDING AS SELECT parent, COUNT_BIG(*) AS n FROM s.Child GROUP BY parent;
GO
CREATE UNIQUE CLUSTERED INDEX IX_Totals ON s.Totals (parent);
GO
CREATE VIEW s.Names AS SELECT name FROM s.Parent;
GO
CREATE TRIGGER s.Names_insert ON s.Names INSTEAD OF INSERT AS SELECT 1;
GO
CREATE TRIGGER s.Parent_delete ON s.Parent AFTER DELETE AS SET NOCOUNT ON;
GO
DISABLE TRIGGER s.Parent_delete ON s.Parent;
GO
CREATE TRIGGER NoDrops ON DATABASE FOR DROP_TABLE AS PRINT 'dropped';
GO
SET QUOTED_IDENTIFIER OFF; SET ANSI_NULLS OFF;
GO
CREATE PROCEDURE s.Old @a int = 1, @b s.Lines READONLY AS SELECT "text", @a;
GO
SET QUOTED_IDENTIFIER ON; SET ANSI_NULLS ON;
GO
CREATE PROCEDURE s.Hidden WITH ENCRYPTION AS SELECT 1;
GO
CREATE FUNCTION s.F(@x int) RETURNS int AS BEGIN RETURN @x END;
GO
CREATE SYNONYM s.Elsewhere FOR other_server.db.dbo.t;
CREATE ROLE Readers AUTHORIZATION dbo;
CREATE USER Ann WITHOUT LOGIN WITH DEFAULT_SCHEMA = s;
ALTER ROLE Readers ADD MEMBER Ann;
ALTER ROLE db_datareader ADD MEMBER Readers;
GRANT SELECT ON SCHEMA::s TO Readers;
GRANT UPDATE ON s.Parent (name) TO Readers;
GRANT EXECUTE ON s.F TO Ann WITH GRANT OPTION;
DENY DELETE ON s.Parent TO Readers;
GRANT REFERENCES ON TYPE::s.Code TO Readers;
CREATE STATISTICS Stat_ratio ON s.Parent (ratio);
ALTER TABLE s.Heap SET (LOCK_ESCALATION = DISABLE);
GO
EXEC sp_addextendedproperty N'About', N'It''s the parent', N'SCHEMA', N's', N'TABLE', N'Parent';
EXEC sp_addextendedproperty N'About', N'a number', N'SCHEMA', N's', N'TABLE', N'Parent', N'COLUMN', N'id';
EXEC sp_addextendedproperty N'About', 42, N'SCHEMA', N's', N'PROCEDURE', N'Old', N'PARAMETER', N'@a';
EXEC sp_addextendedproperty N'About', N'fast', N'SCHEMA', N's', N'TABLE', N'Parent', N'INDEX', N'IX_Parent_rare';
EXEC sp_addextendedproperty N'About', N'code', N'SCHEMA', N's', N'TYPE', N'Code';
EXEC sp_addextendedproperty N'About', N'the database';
EXEC sp_addextendedproperty N'About', N'yearly', N'PARTITION SCHEME', N'Years';
GO
