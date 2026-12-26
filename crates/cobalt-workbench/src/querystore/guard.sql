DECLARE @state int = (SELECT actual_state FROM sys.database_query_store_options);
IF @state = 0
    THROW 50000, N'Query Store is off in this database. To turn it on, run: ALTER DATABASE CURRENT SET QUERY_STORE = ON', 1;
IF @state = 1
    PRINT N'Query Store is read-only here, often because it is full, so recent queries can be missing.';
