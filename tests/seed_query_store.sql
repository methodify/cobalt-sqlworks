-- A database whose Query Store has a procedure that got slower, with a different plan (w-f0b9).
--   sqlcmd -i tests/seed_query_store.sql
-- It waits for the next minute, so that the slow runs are in another interval than the fast ones.
IF DB_ID('cobalt_querystore') IS NOT NULL
BEGIN
    ALTER DATABASE cobalt_querystore SET SINGLE_USER WITH ROLLBACK IMMEDIATE;
    DROP DATABASE cobalt_querystore;
END;
GO
CREATE DATABASE cobalt_querystore;
GO
ALTER DATABASE cobalt_querystore SET QUERY_STORE = ON (OPERATION_MODE = READ_WRITE, QUERY_CAPTURE_MODE = ALL, INTERVAL_LENGTH_MINUTES = 1, DATA_FLUSH_INTERVAL_SECONDS = 60);
GO
USE cobalt_querystore;
GO
ALTER DATABASE SCOPED CONFIGURATION SET PARAMETER_SENSITIVE_PLAN_OPTIMIZATION = OFF;
GO
SET NOCOUNT ON;
CREATE TABLE dbo.visits (id int IDENTITY PRIMARY KEY, site int NOT NULL, seconds int NOT NULL, note char(200) NOT NULL DEFAULT 'x');
INSERT dbo.visits (site, seconds)
SELECT TOP (200000) CASE WHEN n % 1000 = 0 THEN 2 ELSE 1 END, n % 60
FROM (SELECT ROW_NUMBER() OVER (ORDER BY (SELECT NULL)) AS n FROM sys.all_columns a CROSS JOIN sys.all_columns b) x;
CREATE INDEX ix_visits_site ON dbo.visits (site);
GO
CREATE PROCEDURE dbo.site_time @site int AS
SELECT site, SUM(seconds) AS seconds, MAX(note) AS note FROM dbo.visits WHERE site = @site GROUP BY site;
GO
-- fast: the plan for a rare site
EXEC dbo.site_time 2;
GO 20
DECLARE @wait char(8) = '00:00:' + RIGHT('0' + CAST(61 - DATEPART(second, SYSDATETIME()) AS varchar(2)), 2);
IF @wait = '00:00:61' SET @wait = '00:01:00';
IF @wait = '00:00:60' SET @wait = '00:01:00';
WAITFOR DELAY @wait;
GO
-- slow: compiled for the common one
EXEC sp_recompile 'dbo.site_time';
EXEC dbo.site_time 1;
GO
EXEC dbo.site_time 2;
GO 20
EXEC sys.sp_query_store_flush_db;
SELECT CONVERT(varchar(40), MAX(start_time), 127) AS slow_since FROM sys.query_store_runtime_stats_interval;
GO
