// Checks workbooks against the Office Open XML schemas and the extra rules Office applies, with the
// Open XML SDK. Used in CI only; nothing here ships.
//
//   dotnet run --project scripts/validate-xlsx -- <file.xlsx>...

using DocumentFormat.OpenXml;
using DocumentFormat.OpenXml.Packaging;
using DocumentFormat.OpenXml.Validation;

if (args.Length == 0)
{
    Console.Error.WriteLine("usage: validate-xlsx <file.xlsx>...");
    return 2;
}
var failures = 0;
foreach (var path in args)
{
    using var book = SpreadsheetDocument.Open(path, false);
    var validator = new OpenXmlValidator(FileFormatVersions.Microsoft365);
    var errors = validator.Validate(book).ToList();
    foreach (var error in errors)
    {
        Console.Error.WriteLine($"{path}: {error.Part?.Uri} {error.Path?.XPath}: {error.Description}");
    }
    failures += errors.Count;
    Console.WriteLine($"validate: {Path.GetFileName(path)}: {errors.Count} schema errors");
}
return failures == 0 ? 0 : 1;
