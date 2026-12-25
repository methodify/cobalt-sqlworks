-- A database whose default filegroup is not PRIMARY, with every way a place is said or left out.
alter database current add filegroup [DATA];
declare @file nvarchar(max) = N'alter database current add file (name = ''filegroups_data'', filename = '''
    + cast(serverproperty('InstanceDefaultDataPath') as nvarchar(400)) + db_name() + N'_data.ndf'') to filegroup [DATA]';
exec (@file);
alter database current modify filegroup [DATA] default;
go
create type dbo.long_text from varchar(max);
go
create partition function pf (int) as range right for values (10);
create partition scheme ps as partition pf to ([DATA], [PRIMARY]);
go
create table dbo.heap_default (a int, t varchar(max));
create table dbo.heap_alias (a int, t dbo.long_text);
create table dbo.heap_small (a int);
create table dbo.heap_primary (a int, t varchar(max)) on [PRIMARY];
create table dbo.heap_primary_lob_data (a int, t varchar(max)) on [PRIMARY] textimage_on [DATA];
create table dbo.heap_data_lob_primary (a int, t varchar(max)) on [DATA] textimage_on [PRIMARY];
create table dbo.pk_default (a int not null constraint pk1 primary key, b int, x xml, constraint u1 unique (b) on [PRIMARY]);
create table dbo.pk_primary (a int not null constraint pk2 primary key on [PRIMARY], b int, constraint u2 unique (b) on [DATA]);
create index i_same on dbo.pk_primary (b);
create index i_data on dbo.pk_primary (b) on [DATA];
create index i_same on dbo.pk_default (b);
create index i_primary on dbo.pk_default (b) on [PRIMARY];
create table dbo.part (a int not null, b int) on ps(a);
create index i_part on dbo.part (b);
create index i_part_data on dbo.part (b) on [DATA];
create index i_part_primary on dbo.part (b) on [PRIMARY];
create table dbo.cci (a int, index c clustered columnstore);
create type dbo.tt as table (a int not null primary key, b int, index i (b));
go
create view dbo.v with schemabinding as select a, b from dbo.pk_default;
go
create unique clustered index iv on dbo.v (a);
create index iv2 on dbo.v (b) on [PRIMARY];
go
