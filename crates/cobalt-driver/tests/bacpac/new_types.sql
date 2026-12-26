CREATE TABLE dbo.documents (id int NOT NULL PRIMARY KEY, a json NULL, b json NOT NULL, c vector(3) NULL, d vector(3) NOT NULL);
GO
INSERT dbo.documents VALUES (1, N'{"k":[1,2.50,"Zoë 😀"]}', '[]', '[1,2,3]', '[0.5,-1,4]'), (2, NULL, '{"a":1}', NULL, '[7,8.25,1e-30]');
