CREATE SCHEMA sales;
GO
CREATE SCHEMA gone;
GO
CREATE ROLE reader;
GO
CREATE TYPE sales.Code FROM nvarchar(10) NOT NULL;
CREATE TYPE sales.Ids AS TABLE (id int NOT NULL PRIMARY KEY);
CREATE SEQUENCE sales.Numbers AS int START WITH 1 INCREMENT BY 1;
CREATE SYNONYM sales.Alias FOR sales.Customer;
GO
CREATE FUNCTION sales.Twice (@x int) RETURNS int WITH SCHEMABINDING AS BEGIN RETURN @x * 2 END
GO
CREATE TABLE sales.Customer (
    id int IDENTITY(1,1) NOT NULL CONSTRAINT PK_Customer PRIMARY KEY,
    name varchar(20) NOT NULL,
    code sales.Code,
    points int NOT NULL DEFAULT (0),
    level tinyint NOT NULL CONSTRAINT DF_level DEFAULT (1),
    twice AS (sales.Twice(points)),
    note nvarchar(50) NULL,
    old_column int NULL CONSTRAINT DF_old DEFAULT (5),
    CHECK (points >= 0),
    CONSTRAINT CK_level CHECK (level > 0)
);
CREATE INDEX IX_name ON sales.Customer (name) INCLUDE (points);
CREATE INDEX IX_level ON sales.Customer (level);
CREATE INDEX IX_old ON sales.Customer (old_column) WHERE old_column IS NOT NULL;
CREATE TABLE sales.Orders (
    id int NOT NULL,
    customer int NOT NULL,
    amount decimal(9,2) NOT NULL,
    placed datetime2(3) NOT NULL DEFAULT (sysutcdatetime()),
    CONSTRAINT PK_Orders PRIMARY KEY CLUSTERED (id),
    CONSTRAINT FK_Orders_Customer FOREIGN KEY (customer) REFERENCES sales.Customer (id)
);
CREATE TABLE gone.Things (id int NOT NULL PRIMARY KEY, customer int NULL FOREIGN KEY REFERENCES sales.Customer (id));
GO
CREATE VIEW sales.Totals WITH SCHEMABINDING AS SELECT customer, SUM(amount) AS total, COUNT_BIG(*) AS n FROM sales.Orders GROUP BY customer
GO
CREATE UNIQUE CLUSTERED INDEX IX_Totals ON sales.Totals (customer);
GO
CREATE VIEW sales.Named WITH SCHEMABINDING AS SELECT id, name, level FROM sales.Customer
GO
CREATE VIEW sales.OverNamed AS SELECT id, name FROM sales.Named
GO
CREATE PROCEDURE sales.TakeIds @ids sales.Ids READONLY AS SELECT id FROM @ids
GO
CREATE PROCEDURE sales.Same AS SELECT 1 AS one
GO
CREATE PROCEDURE gone.Old AS SELECT 1 AS one
GO
CREATE TRIGGER sales.Watch ON sales.Orders AFTER INSERT AS SET NOCOUNT ON
GO
GRANT SELECT ON sales.Named TO reader;
GRANT EXECUTE ON sales.TakeIds TO reader;
EXEC sys.sp_addextendedproperty N'MS_Description', N'Names', N'SCHEMA', N'sales', N'VIEW', N'Named';
EXEC sys.sp_addextendedproperty N'MS_Description', N'Customers', N'SCHEMA', N'sales', N'TABLE', N'Customer';
GO
INSERT sales.Customer (name, code, points, level, note) VALUES ('Ada', N'A', 10, 1, N'first'), ('Béa', N'B', 20, 2, NULL);
INSERT sales.Orders (id, customer, amount) VALUES (1, 1, 10.50), (2, 1, 20.25), (3, 2, 5);
INSERT gone.Things VALUES (1, 1);
