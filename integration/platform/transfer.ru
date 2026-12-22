PREFIX lib: <urn:library:>
DELETE { lib:ada lib:borrows ?item }
INSERT { lib:bo lib:borrows ?item }
WHERE  { lib:ada lib:borrows ?item }
