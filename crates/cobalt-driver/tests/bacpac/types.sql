SET QUOTED_IDENTIFIER ON; SET ANSI_NULLS ON;
GO
CREATE TYPE dbo.Code FROM char(4) NOT NULL;
GO
CREATE SEQUENCE dbo.Numbers AS bigint START WITH 10 INCREMENT BY 5;
GO
CREATE TABLE dbo.fixed_text (id int NOT NULL PRIMARY KEY, a char(5) NOT NULL, b char(5) NULL, c dbo.Code, d nchar(3) NOT NULL, e varchar(20) COLLATE Japanese_CI_AS NULL, f varchar(20) COLLATE Latin1_General_100_CI_AS_SC_UTF8 NULL, g varchar(8000) NULL, h binary(4) NOT NULL, i char(6) COLLATE Japanese_CI_AS NOT NULL, j char(6) COLLATE Latin1_General_100_CI_AS_SC_UTF8 NOT NULL);
INSERT dbo.fixed_text VALUES (1,'ab','cd','C1',N'xy',N'日本',N'日本€',REPLICATE('z',8000),0x01,N'日本',N'é'),(2,'','','',N'',NULL,NULL,'',0x,'',''),(3,'abcde',NULL,'WXYZ',N'日本語','','',NULL,0xFFFFFFFF,'abcdef',N'日本');
CREATE TABLE dbo.versions (id int NOT NULL PRIMARY KEY, v rowversion, name nvarchar(10));
INSERT dbo.versions(id,name) VALUES (1,N'one'),(2,NULL);
CREATE TABLE dbo.times (id int NOT NULL PRIMARY KEY, t0 time(0), t3 time(3) NOT NULL, t7 time(7), d0 datetime2(0), d4 datetime2(4) NOT NULL, d7 datetime2(7), o0 datetimeoffset(0), o3 datetimeoffset(3) NOT NULL, o7 datetimeoffset(7), dt datetime NOT NULL, sd smalldatetime NOT NULL, d date NOT NULL);
INSERT dbo.times VALUES (1,'23:59:59','01:02:03.456','23:59:59.9999999','9999-12-31 23:59:59','2024-02-29 12:34:56.7891','0001-01-01 00:00:00.0000001','2024-01-01 00:30:00 +05:30','2024-06-01 10:00:00.123 -08:00','9999-12-31 09:59:59.9999999 -14:00','9999-12-31 23:59:59.997','2079-06-06 23:59','0001-01-01'),(2,NULL,'00:00',NULL,NULL,'1900-01-01',NULL,NULL,'1900-01-01 00:00 +00:00',NULL,'1753-01-01','1900-01-01','9999-12-31');
CREATE TABLE dbo.variants (id int NOT NULL PRIMARY KEY, v sql_variant);
INSERT dbo.variants VALUES (1,NULL),
    (2,CONVERT(sql_variant,CAST(1 AS int))),
    (3,CONVERT(sql_variant,CAST(12.34 AS decimal(10,2)))),
    (4,CONVERT(sql_variant,CAST('12:34:56.789' AS time(3)))),
    (5,CONVERT(sql_variant,CAST('2024-01-02 03:04:05.1234' AS datetime2(4)))),
    (6,CONVERT(sql_variant,CAST('2024-01-02 03:04:05 +02:00' AS datetimeoffset(0)))),
    (7,CONVERT(sql_variant,CAST(N'日本' AS nvarchar(30)))),
    (8,CONVERT(sql_variant,CAST('abc' AS varchar(30)))),
    (9,CONVERT(sql_variant,CAST(0x010203 AS varbinary(9)))),
    (10,CONVERT(sql_variant,NEWID())),
    (11,CONVERT(sql_variant,CAST(-1.5 AS money))),
    (12,CONVERT(sql_variant,CAST(1 AS bit))),
    (13,CONVERT(sql_variant,CAST(2.5 AS float))),
    (14,CONVERT(sql_variant,CAST('2024-05-06' AS date))),
    (15,CONVERT(sql_variant,CAST('2024-05-06 07:08' AS smalldatetime))),
    (16,CONVERT(sql_variant,CAST('2024-05-06 07:08:09.123' AS datetime))),
    (17,CONVERT(sql_variant,CAST('q' AS char(3)))),
    (18,CONVERT(sql_variant,CAST(-7.125 AS decimal(38,20)))),
    (19,CONVERT(sql_variant,CAST(-3.25 AS smallmoney))),
    (20,CONVERT(sql_variant,CAST(1.5 AS real))),
    (21,CONVERT(sql_variant,CAST(9 AS bigint))),
    (22,CONVERT(sql_variant,CAST(9 AS tinyint))),
    (23,CONVERT(sql_variant,CAST('12:34:56' AS time(0)))),
    (24,CONVERT(sql_variant,CAST('12:34:56.7891234' AS time(7)))),
    (25,CONVERT(sql_variant,CAST('2024-01-02 03:04:05' AS datetime2(0)))),
    (26,CONVERT(sql_variant,CAST('2024-01-02 03:04:05.1234567 -05:30' AS datetimeoffset(7)))),
    (27,CONVERT(sql_variant,'')),
    (28,CONVERT(sql_variant,CAST(0x01 AS binary(4)))),
    (29,CONVERT(sql_variant,CAST(N'日本' COLLATE Japanese_CI_AS AS varchar(9)))),
    (30,CONVERT(sql_variant,CAST(N'ab' AS nchar(4))));
CREATE TABLE dbo.large (id bigint IDENTITY(5,3) NOT NULL PRIMARY KEY, a varchar(max), b nvarchar(max) NOT NULL, c varbinary(max), d xml, e text, f ntext, g image, h geography, i geometry, j hierarchyid, k sysname);
INSERT dbo.large(a,b,c,d,e,f,g,h,i,j,k) VALUES (REPLICATE(CAST('é' AS varchar(max)),20000),REPLICATE(CAST(N'語' AS nvarchar(max)),20000),0x0102,N'<a b="1">x&amp;y<c/> </a>','text é',N'ntext 語',0x0A0B,geography::Point(1,2,4326),geometry::STGeomFromText('LINESTRING(0 0,1 1)',0),'/1/2/','n'),(NULL,N'',NULL,NULL,NULL,NULL,NULL,NULL,NULL,NULL,'m'),('',NCHAR(0xD800)+N'a',0x,N'','',N'',0x,NULL,NULL,'/','');
DELETE dbo.large WHERE id=11;
CREATE TABLE dbo.numbers_ (id int NOT NULL PRIMARY KEY, a decimal(5,0) NOT NULL, b decimal(38,38), c numeric(28,10), m money NOT NULL, sm smallmoney, r real NOT NULL, f float NOT NULL, bt bit NOT NULL, g uniqueidentifier NOT NULL, ti tinyint NOT NULL, bi bigint NOT NULL, sp int SPARSE NULL, comp AS id*2, comp2 AS id*3 PERSISTED);
INSERT dbo.numbers_(id,a,b,c,m,sm,r,f,bt,g,ti,bi,sp) VALUES (1,-12345,0.12345678901234567890123456789012345678,-123456789012345678.0123456789,-922337203685477.5808,-214748.3648,-1.17E-38,1.7976931348623157E308,1,NEWID(),255,-9223372036854775808,5),(2,0,NULL,NULL,922337203685477.5807,NULL,0,0,0,NEWID(),0,0,NULL);
CREATE TABLE dbo.[Odd %name/x] ([when] int NOT NULL, [a]]b] nvarchar(5), CONSTRAINT [PK odd] PRIMARY KEY ([when]));
INSERT dbo.[Odd %name/x] VALUES (1,N'x');
CREATE TABLE dbo.heap_ (a int, b varchar(10));
INSERT dbo.heap_ VALUES (1,'a'),(1,'a'),(NULL,NULL);
CREATE TABLE dbo.empty_ (a int);
CREATE TABLE dbo.temporal_ (id int NOT NULL PRIMARY KEY, x int, s datetime2(7) GENERATED ALWAYS AS ROW START HIDDEN NOT NULL, e datetime2(7) GENERATED ALWAYS AS ROW END HIDDEN NOT NULL, PERIOD FOR SYSTEM_TIME (s,e)) WITH (SYSTEM_VERSIONING = ON (HISTORY_TABLE = dbo.temporal_history));
GO
INSERT dbo.temporal_(id,x) VALUES (1,1),(2,2);
WAITFOR DELAY '00:00:00.1';
UPDATE dbo.temporal_ SET x=5 WHERE id=1;
DECLARE @n bigint; SET @n = NEXT VALUE FOR dbo.Numbers; SET @n = NEXT VALUE FOR dbo.Numbers;
GO
CREATE FUNCTION dbo.Twice(@n int) RETURNS int WITH SCHEMABINDING AS BEGIN RETURN @n*2 END;
GO
CREATE TABLE dbo.parent_ (id int NOT NULL PRIMARY KEY, n int NOT NULL CONSTRAINT DF_n DEFAULT (dbo.Twice(3)), tw AS dbo.Twice(n), CONSTRAINT CK_n CHECK (dbo.Twice(n) > 0));
CREATE TABLE dbo.child_ (id int NOT NULL PRIMARY KEY, p int NOT NULL CONSTRAINT FK_p REFERENCES dbo.parent_(id), q int CONSTRAINT UQ_q UNIQUE);
INSERT dbo.parent_(id) VALUES (1),(2); INSERT dbo.child_ VALUES (1,1,1),(2,2,2);
CREATE INDEX IX_p ON dbo.child_(p) INCLUDE (q);
ALTER TABLE dbo.child_ NOCHECK CONSTRAINT FK_p; INSERT dbo.child_ VALUES (3,99,3);
GO
CREATE VIEW dbo.kids WITH SCHEMABINDING AS SELECT c.id, c.p FROM dbo.child_ c;
GO
CREATE UNIQUE CLUSTERED INDEX IX_kids ON dbo.kids(id);
GO
CREATE TRIGGER dbo.on_child ON dbo.child_ AFTER INSERT AS THROW 50001, 'the trigger ran', 1;
GO
CREATE VIEW dbo.then_ AS SELECT * FROM dbo.temporal_ FOR SYSTEM_TIME ALL;
GO
