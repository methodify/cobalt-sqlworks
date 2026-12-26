-- Query Store: the queries that got slower. Right-click a row > Compare plans.
-- The recent period against the one before it, in UTC. To change them, change these lines.
DECLARE @recent datetimeoffset = DATEADD(hour, -24, SYSUTCDATETIME());
DECLARE @before datetimeoffset = DATEADD(day, -7, @recent);
DECLARE @rise float = 1.25; -- the average rose by at least 25%

{guard}
WITH by_plan AS (
    SELECT {query} AS query_id, p.plan_id,
        SUM(CASE WHEN i.end_time > @recent THEN s.count_executions ELSE 0 END) AS runs_now,
        SUM(CASE WHEN i.end_time > @recent THEN s.avg_duration * s.count_executions ELSE 0 END) AS now,
        SUM(CASE WHEN i.end_time > @recent THEN 0 ELSE s.count_executions END) AS runs_before,
        SUM(CASE WHEN i.end_time > @recent THEN 0 ELSE s.avg_duration * s.count_executions END) AS before
    FROM sys.query_store_runtime_stats_interval AS i
    JOIN sys.query_store_runtime_stats AS s ON s.runtime_stats_interval_id = i.runtime_stats_interval_id
    JOIN sys.query_store_plan AS p ON p.plan_id = s.plan_id{variants}
    WHERE i.end_time > @before
        AND s.execution_type = 0 -- without the runs that were cancelled or failed
    GROUP BY {query}, p.plan_id
),
ranked AS (
    SELECT *,
        ROW_NUMBER() OVER (PARTITION BY query_id ORDER BY now DESC) AS place_now,
        ROW_NUMBER() OVER (PARTITION BY query_id ORDER BY before DESC) AS place_before
    FROM by_plan
),
by_query AS (
    SELECT query_id,
        SUM(runs_now) AS runs_now, SUM(now) / NULLIF(SUM(runs_now), 0) AS now,
        SUM(runs_before) AS runs_before, SUM(before) / NULLIF(SUM(runs_before), 0) AS before,
        COUNT(*) AS plans,
        MAX(CASE place_now WHEN 1 THEN plan_id END) AS plan_id,
        MAX(CASE place_before WHEN 1 THEN plan_id END) AS plan_id_before
    FROM ranked
    GROUP BY query_id
),
slower AS (
    SELECT TOP (50) *, (now - before) * runs_now AS extra
    FROM by_query
    WHERE now >= before * @rise
    ORDER BY (now - before) * runs_now DESC
)
SELECT
    CAST(b.extra / 1000 AS decimal(18, 1)) AS extra_ms,
    OBJECT_SCHEMA_NAME(q.object_id) + N'.' + OBJECT_NAME(q.object_id) AS module,
    t.query_sql_text AS query,
    CAST(b.before / 1000 AS decimal(18, 2)) AS avg_ms_before,
    CAST(b.now / 1000 AS decimal(18, 2)) AS avg_ms_now,
    b.runs_before, b.runs_now, b.plans,
    b.query_id, b.plan_id, b.plan_id_before
FROM slower AS b
JOIN sys.query_store_query AS q ON q.query_id = b.query_id
JOIN sys.query_store_query_text AS t ON t.query_text_id = q.query_text_id
ORDER BY b.extra DESC;
