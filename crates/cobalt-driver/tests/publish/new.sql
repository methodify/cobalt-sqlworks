CREATE SCHEMA sales;
GO
CREATE SCHEMA extra;
GO
CREATE ROLE reader;
CREATE ROLE writer;
GO
CREATE TYPE sales.Code FROM nvarchar(10) NOT NULL;
CREATE TYPE sales.Ids AS TABLE (id bigint NOT NULL PRIMARY KEY, note nvarchar(20) NULL);
CREATE SEQUENCE sales.Numbers AS int START WITH 1 INCREMENT BY 5 CACHE 10;
CREATE SYNONYM sales.Alias FOR sales.Orders;
GO
CREATE FUNCTION sales.Twice (@x int) RETURNS int WITH SCHEMABINDING AS BEGIN RETURN @x + @x END
GO
CREATE TABLE sales.Customer (
    id int IDENTITY(1,1) NOT NULL CONSTRAINT PK_Customer PRIMARY KEY,
    name nvarchar(40) NOT NULL,
    code sales.Code,
    points int NOT NULL CONSTRAINT DF_points DEFAULT (0),
    level int NOT NULL CONSTRAINT DF_level DEFAULT (2),
    note nvarchar(200) NULL,
    since date NOT NULL CONSTRAINT DF_since DEFAULT ('2026-01-01'),
    twice AS (sales.Twice(points)),
    CONSTRAINT CK_points CHECK (points >= 0),
    CONSTRAINT CK_level CHECK (level > 0 AND level < 100)
);
CREATE INDEX IX_name ON sales.Customer (name) INCLUDE (points, level);
CREATE INDEX IX_level ON sales.Customer (level) WITH (DATA_COMPRESSION = PAGE);
CREATE UNIQUE INDEX IX_code ON sales.Customer (code);
CREATE TABLE sales.Orders (
    id bigint NOT NULL,
    customer int NOT NULL,
    amount decimal(12,2) NOT NULL,
    placed datetime2(3) NOT NULL DEFAULT (sysutcdatetime()),
    CONSTRAINT PK_Orders PRIMARY KEY CLUSTERED (id),
    CONSTRAINT FK_Orders_Customer FOREIGN KEY (customer) REFERENCES sales.Customer (id) ON DELETE CASCADE
);
CREATE TABLE extra.Lines (
    [order] bigint NOT NULL CONSTRAINT FK_Lines_Orders REFERENCES sales.Orders (id),
    line int NOT NULL,
    CONSTRAINT PK_Lines PRIMARY KEY ([order], line)
);
GO
CREATE VIEW sales.Totals WITH SCHEMABINDING AS SELECT customer, SUM(amount) AS total, COUNT_BIG(*) AS n FROM sales.Orders GROUP BY customer
GO
CREATE UNIQUE CLUSTERED INDEX IX_Totals ON sales.Totals (customer);
GO
CREATE VIEW sales.Named WITH SCHEMABINDING AS SELECT id, name, level FROM sales.Customer
GO
CREATE VIEW sales.OverNamed AS SELECT id, name, level FROM sales.Named
GO
CREATE PROCEDURE sales.TakeIds @ids sales.Ids READONLY AS SELECT id FROM @ids
GO
CREATE PROCEDURE sales.Same AS SELECT 1 AS one
GO
CREATE PROCEDURE extra.Fresh AS SELECT * FROM sales.OverNamed
GO
CREATE TRIGGER sales.Watch ON sales.Orders AFTER INSERT, UPDATE AS SET NOCOUNT ON
GO
GRANT SELECT ON sales.Named TO reader;
GRANT EXECUTE ON sales.TakeIds TO reader;
GRANT EXECUTE ON extra.Fresh TO writer;
EXEC sys.sp_addextendedproperty N'MS_Description', N'Names', N'SCHEMA', N'sales', N'VIEW', N'Named';
EXEC sys.sp_addextendedproperty N'MS_Description', N'Everyone who buys', N'SCHEMA', N'sales', N'TABLE', N'Customer';
