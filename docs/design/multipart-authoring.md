# Multipart Authoring

Multipart fields use the existing domain's typed parts, not the text-only form
projection. `RequestBodyItem::MultipartParts` preserves file paths, enabled
states, content types and explicit filenames. The text-only `Multipart` input
constructor still represents text rows; the native editor never uses it to
flatten imported or saved file parts. Literal `!!` in a Text row is ordinary
text, not a request to read the filesystem.

GPUI Kit DataTable owns both scrolling axes. Input, Select, Checkbox and Button
own editing and interaction. Stable row IDs and request ownership fence deferred
input events and file-picker completions. Adding is capped at 128 editor rows;
previously imported rows are not silently truncated. Save and Send flush the
typed editor rather than rebuilding multipart from generic key/value rows.

The domain distinguishes a File with its original basename from a NamedFile
with an explicit wire filename. Script projection preserves both. Filenames
must be nonempty and cannot contain control characters or path separators after
template expansion. The existing artifact reader enforces file size bounds;
reqwest owns multipart encoding. Disabled fields do not read files.

File selection stores a reference only. Save, recovery and native archives do
not embed the file or copy it into another workspace. Sending or explicit code
export reads referenced files; exported generated code can contain their bytes.
Import does not read referenced files. Users must review imported paths before
Send or code export. A filename override changes only Content-Disposition, not
the source path.
