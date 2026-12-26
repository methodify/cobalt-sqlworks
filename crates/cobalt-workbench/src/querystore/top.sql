-- Query Store: the queries that took the most time. Right-click a row > Open plan.
-- Times are in UTC. To look further back, change this line.
DECLARE @from datetimeoffset = DATEADD(hour, -24, SYSUTCDATETIME());

{guard}
WITH by_plan AS (
    SELECT {query} AS query_id, p.plan_id,
        SUM(s.count_executions) AS runs,
        SUM(s.avg_duration * s.count_executions) AS duration,
        MAX(s.max_duration) AS slowest,
        SUM(s.avg_cpu_time * s.count_executions) AS cpu,
        SUM(s.avg_logical_io_reads * s.count_executions) AS reads,
        MAX(s.last_execution_time) AS last_run
    FROM sys.query_store_runtime_stats_interval AS i
    JOIN sys.query_store_runtime_stats AS s ON s.runtime_stats_interval_id = i.runtime_stats_interval_id
    JOIN sys.query_store_plan AS p ON p.plan_id = s.plan_id{variants}
    WHERE i.end_time > @from
    GROUP BY {query}, p.plan_id
),
ranked AS (
    SELECT *, ROW_NUMBER() OVER (PARTITION BY query_id ORDER BY duration DESC) AS place FROM by_plan
),
by_query AS (
    SELECT TOP (50) query_id,
        SUM(runs) AS runs, SUM(duration) AS duration, MAX(slowest) AS slowest, SUM(cpu) AS cpu, SUM(reads) AS reads,
        COUNT(*) AS plans, MAX(last_run) AS last_run,
        MAX(CASE place WHEN 1 THEN plan_id END) AS plan_id,
        MAX(CASE place WHEN 2 THEN plan_id END) AS other_plan_id
    FROM ranked
    GROUP BY query_id
    ORDER BY SUM(duration) DESC
)
SELECT
    CAST(b.duration / 1000 AS decimal(18, 1)) AS total_ms,
    OBJECT_SCHEMA_NAME(q.object_id) + N'.' + OBJECT_NAME(q.object_id) AS module,
    t.query_sql_text AS query,
    CAST(b.duration / b.runs / 1000 AS decimal(18, 2)) AS avg_ms,
    CAST(b.slowest / 1000.0 AS decimal(18, 2)) AS slowest_ms,
    b.runs,
    CAST(b.cpu / 1000 AS decimal(18, 1)) AS cpu_ms,
    CAST(b.reads / b.runs AS decimal(18, 0)) AS avg_reads,
    b.plans,
    CAST(b.last_run AS datetime2(0)) AS last_run,
    b.query_id, b.plan_id, b.other_plan_id
FROM by_query AS b
JOIN sys.query_store_query AS q ON q.query_id = b.query_id
JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
ORDER BY b.duration DESC;
