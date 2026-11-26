"""Deterministic in-process WebDAV fixture for CLI contract tests."""

from dataclasses import dataclass, replace
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import base64
import fnmatch
import copy
import ssl
import threading
import xml.etree.ElementTree as ET
from urllib.parse import quote, unquote, urlsplit
from xml.sax.saxutils import escape, quoteattr


@dataclass(frozen=True)
class LockState:
    token: str
    owner: str | None
    scope: str
    depth: str
    timeout: str


@dataclass(frozen=True)
class ResourceState:
    path: str
    is_collection: bool
    content: bytes
    modified: str
    properties: dict[str, str]
    lock_token: str | None
    versions: tuple[bytes, ...]
    labels: tuple[str, ...]
    lock_owner: str | None = None
    lock_scope: str = "exclusive"
    lock_depth: str = "0"
    lock_timeout: str = "Infinite"
    additional_locks: tuple[LockState, ...] = ()


class WebDAVServer:
    FIXED_TIME = "Tue, 01 Jan 2019 00:00:00 GMT"

    def __init__(self):
        self._lock = threading.RLock()
        self._auth = None
        self._reset_state()
        owner = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"
            server_version = "BaseHTTP/0.6"
            sys_version = "Python/3.11.2"
            def log_message(self, *_args):
                pass
            def date_time_string(self, timestamp=None):
                return owner.FIXED_TIME
            def do_OPTIONS(self):
                path_status = owner._options_path_statuses.get(self._path())
                if path_status is not None:
                    return self._respond(
                        path_status, b"OPTIONS failed"
                    )
                if owner._options_status is not None:
                    return self._respond(
                        owner._options_status, b"OPTIONS failed"
                    )
                allowed = [
                    "OPTIONS", "GET", "HEAD", "PUT", "DELETE", "MKCOL",
                    "PROPFIND", "PROPPATCH", "SEARCH",
                ]
                if owner._supports_locks:
                    allowed.extend(("LOCK", "UNLOCK"))
                allowed.extend(("MOVE", "COPY"))
                dav = "1" if owner._supports_dav else ""
                if owner._supports_dav and owner._supports_locks:
                    dav += ", 2"
                if owner._supports_executable:
                    separator = ", " if dav else ""
                    dav += separator + "<http://apache.org/dav/propset/fs/1>"
                self._respond(200, b"", {
                    "Allow": ", ".join(allowed),
                    "DAV": dav,
                })
            def do_HEAD(self): self._serve_read(head=True)
            def do_GET(self):
                with owner._lock:
                    drop_connection = owner._drop_next_get
                    owner._drop_next_get = False
                if drop_connection:
                    self.close_connection = True
                    self.connection.close()
                    return
                path = self._path()
                self._serve_read()
                with owner._lock:
                    conflict = owner._etag_conflict_after_get
                    if conflict and conflict[0] == path:
                        resource = owner._resources.get(path)
                        if resource:
                            owner._resources[path] = replace(
                                resource, content=conflict[1]
                            )
                            owner._etags[path] = conflict[2]
                        owner._etag_conflict_after_get = None
            def do_PUT(self):
                path = self._path()
                length = int(self.headers.get("Content-Length", "0"))
                data = self.rfile.read(length)
                with owner._lock:
                    if not owner._authorized(self): return
                    if owner._put_status is not None:
                        return self._respond(
                            owner._put_status, b"PUT failed"
                        )
                    if (
                        self.headers.get("If-Match") is not None
                        and self.headers["If-Match"]
                        != owner._etags.get(path)
                    ):
                        return self._respond(412, b"Precondition Failed")
                    parent = path.rsplit("/", 1)[0] + "/"
                    if path not in owner._resources and parent not in owner._resources:
                        return self._respond(409, b"Conflict")
                    existing = owner._resources.get(path)
                    existed = existing is not None
                    if (existing and existing.versions
                            and "{DAV:}checked-out" not in existing.properties):
                        return self._respond(409, b"Conflict")
                    if existing:
                        owner._resources[path] = replace(
                            existing, content=data, modified=owner.FIXED_TIME
                        )
                    else:
                        owner._resources[path] = ResourceState(
                            path, False, data, owner.FIXED_TIME, {}, None,
                            (), (),
                        )
                    if path in owner._etags:
                        owner._etags[path] = '"updated"'
                self._respond(204 if existed else 201, b"")
            def do_MKCOL(self):
                path = self._path().rstrip("/") + "/"
                with owner._lock:
                    if not owner._authorized(self): return
                    if path in owner._resources: return self._respond(405, b"Method Not Allowed")
                    if not any(p.endswith("/") and path.startswith(p) for p in owner._resources): return self._respond(409, b"Conflict")
                    owner._resources[path] = ResourceState(path, True, b"", owner.FIXED_TIME, {}, None, (), ())
                self._respond(201, b"")
            def do_DELETE(self):
                path = self._path()
                with owner._lock:
                    if not owner._authorized(self): return
                    if path not in owner._resources: return self._respond(404, b"Not Found")
                    prefix = path if path.endswith("/") else path + "/"
                    for resource_path in list(owner._resources):
                        if resource_path == path or resource_path == prefix or resource_path.startswith(prefix):
                            del owner._resources[resource_path]
                self._respond(204, b"")
            def do_PROPFIND(self):
                path = self._path()
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    request_root = ET.fromstring(body) if body else None
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                propname = request_root is not None and (
                    request_root.find(".//{DAV:}propname") is not None
                )
                allprop = request_root is None or (
                    request_root.find(".//{DAV:}allprop") is not None
                )
                requested = None
                if request_root is not None and not propname and not allprop:
                    prop = request_root.find(".//{DAV:}prop")
                    if prop is not None:
                        requested = {item.tag for item in prop}
                with owner._lock:
                    if not owner._authorized(self): return
                    redirect = owner._propfind_redirects.get(path)
                    if redirect is not None:
                        return self._respond(
                            301, b"Moved Permanently", {"Location": redirect}
                        )
                    failure = owner._propfind_path_failures.get(path)
                    if failure is not None:
                        status, remaining = failure
                        if remaining <= 1:
                            del owner._propfind_path_failures[path]
                        else:
                            owner._propfind_path_failures[path] = (
                                status, remaining - 1
                            )
                        return self._respond(
                            status, b"PROPFIND failed"
                        )
                    path_status = owner._propfind_path_statuses.get(path)
                    if path_status is not None:
                        return self._respond(
                            path_status, b"PROPFIND failed"
                        )
                    if owner._propfind_status is not None:
                        return self._respond(
                            owner._propfind_status, b"PROPFIND failed"
                        )
                    if (
                        not owner._supports_locks
                        and requested is not None
                        and "{DAV:}lockdiscovery" in requested
                    ):
                        return self._respond(405, b"Method Not Allowed")
                    collection_path = path.rstrip("/") + "/"
                    target = (
                        collection_path
                        if collection_path in owner._resources else path
                    )
                    if target not in owner._resources:
                        return self._respond(404, b"Not Found")
                    target_prefix = target.rstrip("/") + "/"
                    names = [
                        resource_path for resource_path in owner._resources
                        if resource_path == target or (
                            self.headers.get("Depth", "0") != "0"
                            and resource_path.startswith(target_prefix)
                        )
                    ]
                    xml = "<?xml version='1.0'?><D:multistatus xmlns:D='DAV:'>"
                    for name in names:
                        failed_status = owner._propfind_resource_statuses.get(
                            name
                        )
                        if failed_status is not None:
                            reason = HTTPStatus(failed_status).phrase
                            xml += (
                                "<D:response><D:href>"
                                + quote(name, safe="/")
                                + "</D:href><D:status>HTTP/1.1 "
                                + str(failed_status) + " " + reason
                                + "</D:status></D:response>"
                            )
                            continue
                        resource = owner._resources[name]
                        href = owner._propfind_href_overrides.get(name, name)
                        property_errors = (
                            owner._propfind_property_errors.get(name, {})
                        )
                        collection = resource.is_collection
                        resource_type = "<D:collection/>" if collection else ""
                        xml += (
                            "<D:response><D:href>"
                            + quote(href, safe="/") + "</D:href>"
                            "<D:propstat><D:prop><D:resourcetype>"
                            + resource_type + "</D:resourcetype>"
                        )
                        if "{DAV:}getcontentlength" not in property_errors:
                            xml += (
                                "<D:getcontentlength>"
                                + str(len(resource.content))
                                + "</D:getcontentlength>"
                            )
                        if "{DAV:}getlastmodified" not in property_errors:
                            xml += (
                                "<D:getlastmodified>"
                                + resource.modified + "</D:getlastmodified>"
                            )
                        properties = resource.properties
                        for key, value in properties.items():
                            include_property = (
                                propname or allprop or requested is None
                                or key in requested
                            )
                            if include_property and key not in property_errors:
                                xml += self._property_element(
                                    key, None if propname else value
                                )
                        include_lock = owner._supports_locks and (
                            propname or allprop or requested is None
                            or "{DAV:}lockdiscovery" in requested
                        )
                        active_locks = self._active_locks(name)
                        if (
                            include_lock
                            and "{DAV:}lockdiscovery" not in property_errors
                        ):
                            if propname:
                                xml += "<D:lockdiscovery/>"
                            else:
                                xml += self._lockdiscovery_element(active_locks)
                        xml += (
                            "</D:prop><D:status>HTTP/1.1 200 OK</D:status>"
                            "</D:propstat>"
                        )
                        for key, failed_status in property_errors.items():
                            include_error = (
                                propname or allprop or requested is None
                                or key in requested
                            )
                            if not include_error:
                                continue
                            reason = HTTPStatus(failed_status).phrase
                            xml += (
                                "<D:propstat><D:prop>"
                                + self._property_element(key, None)
                                + "</D:prop><D:status>HTTP/1.1 "
                                + str(failed_status) + " " + reason
                                + "</D:status></D:propstat>"
                            )
                        missing = []
                        if requested is not None:
                            known = {
                                "{DAV:}resourcetype",
                                "{DAV:}getcontentlength",
                                "{DAV:}getlastmodified",
                                "{DAV:}lockdiscovery",
                            } | set(properties)
                            missing = sorted(requested - known)
                        if missing and not owner._omit_missing_prop_status:
                            xml += "<D:propstat><D:prop>"
                            for key in missing:
                                xml += self._property_element(key, None)
                            xml += (
                                "</D:prop><D:status>HTTP/1.1 404 Not Found"
                                "</D:status></D:propstat>"
                            )
                        if allprop and not propname:
                            for key, failed_status in (
                                owner._allprop_property_errors.items()
                            ):
                                reason = HTTPStatus(failed_status).phrase
                                xml += (
                                    "<D:propstat><D:prop>"
                                    + self._property_element(key, None)
                                    + "</D:prop><D:status>HTTP/1.1 "
                                    + str(failed_status) + " " + reason
                                    + "</D:status></D:propstat>"
                                )
                        xml += "</D:response>"
                    xml += "</D:multistatus>"
                self._respond(
                    207, xml.encode(),
                    {"Content-Type": "application/xml; charset=utf-8"},
                )
            def do_SEARCH(self):
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    request_root = ET.fromstring(body)
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                basicsearch = request_root.find("./{DAV:}basicsearch")
                if basicsearch is None:
                    return self._respond(400, b"Bad Request")
                scope = basicsearch.find("./{DAV:}from/{DAV:}scope")
                if scope is None:
                    return self._respond(400, b"Bad Request")
                href = scope.findtext("{DAV:}href")
                depth = scope.findtext("{DAV:}depth")
                if not href or depth is None:
                    return self._respond(400, b"Bad Request")
                scope_path = urlsplit(href).path
                depth = depth.strip().lower()
                if not scope_path.startswith("/") or depth not in {
                    "0", "1", "infinity",
                }:
                    return self._respond(400, b"Bad Request")
                where = basicsearch.find("./{DAV:}where")
                conditions = list(where) if where is not None else []
                if len(conditions) > 1:
                    return self._respond(400, b"Bad Request")
                with owner._lock:
                    if not owner._authorized(self): return
                    if owner._search_response_body is not None:
                        return self._respond(
                            207, owner._search_response_body,
                            {"Content-Type": "application/xml; charset=utf-8"},
                        )
                    target = self._normalized_resource_path(
                        unquote(scope_path)
                    )
                    if target not in owner._resources:
                        return self._respond(404, b"Not Found")
                    prefix = target.rstrip("/") + "/"
                    matches = []
                    for resource_path, resource in owner._resources.items():
                        if resource_path != target:
                            in_scope = resource_path.startswith(prefix)
                            if depth == "0" or not in_scope:
                                continue
                            if depth == "1":
                                relative = resource_path[len(prefix):]
                                relative = relative.rstrip("/")
                                if "/" in relative:
                                    continue
                        if conditions and not self._matches_search(
                            conditions[0], resource_path, resource
                        ):
                            continue
                        matches.append((resource_path, resource))
                    order = self._search_order(request_root)
                    for name, descending in reversed(order):
                        matches.sort(
                            key=lambda item: self._search_sort_value(
                                self._search_value(name, item[0], item[1])
                            ),
                            reverse=descending,
                        )
                    xml = "<?xml version='1.0'?><D:multistatus xmlns:D='DAV:'>"
                    for resource_path, resource in matches:
                        collection = (
                            "<D:collection/>" if resource.is_collection else ""
                        )
                        content_type = (
                            "httpd/unix-directory" if resource.is_collection
                            else "text/plain"
                        )
                        xml += (
                            "<D:response><D:href>"
                            + quote(resource_path, safe="/")
                            + "</D:href><D:propstat><D:prop>"
                            "<D:creationdate>2019-01-01T00:00:00Z"
                            "</D:creationdate><D:displayname>"
                            + escape(
                                resource_path.rstrip("/").rsplit("/", 1)[-1]
                            )
                            + "</D:displayname><D:getcontentlanguage>en"
                            "</D:getcontentlanguage>"
                            "<D:getetag>\"contract-etag\""
                            "</D:getetag><D:lockdiscovery><D:lockentry>"
                            "<D:lockscope><D:exclusive/></D:lockscope>"
                            "<D:locktype><D:write/></D:locktype>"
                            "</D:lockentry></D:lockdiscovery><D:source/>"
                            "<D:supportedlock/><D:resourcetype>" + collection
                            + "</D:resourcetype><D:getcontentlength>"
                            + str(len(resource.content))
                            + "</D:getcontentlength><D:getlastmodified>"
                            + escape(resource.modified)
                            + "</D:getlastmodified><D:getcontenttype>"
                            + content_type + "</D:getcontenttype>"
                        )
                        for key, value in resource.properties.items():
                            xml += self._property_element(key, value)
                        xml += (
                            "</D:prop><D:status>HTTP/1.1 200 OK</D:status>"
                            "</D:propstat></D:response>"
                        )
                    xml += "</D:multistatus>"
                self._respond(
                    207, xml.encode(),
                    {"Content-Type": "application/xml; charset=utf-8"},
                )
            def do_VERSION_CONTROL(self):
                return self._version_request("version")
            def do_CHECKOUT(self):
                return self._version_request("checkout")
            def do_CHECKIN(self):
                return self._version_request("checkin")
            def do_UNCHECKOUT(self):
                return self._version_request("uncheckout")
            def _version_request(self, action):
                path = self._normalized_resource_path(self._path())
                checked_in_name = "{DAV:}checked-in"
                checked_out_name = "{DAV:}checked-out"
                with owner._lock:
                    if not owner._authorized(self): return
                    if not owner._supports_versioning:
                        return self._respond(405, b"Method Not Allowed")
                    resource = owner._resources.get(path)
                    if resource is None:
                        return self._respond(404, b"Not Found")
                    properties = dict(resource.properties)
                    versions = resource.versions
                    checked_in = properties.get(checked_in_name)
                    checked_out = properties.get(checked_out_name)
                    if action == "version":
                        if versions:
                            return self._respond(409, b"Conflict")
                        versions = (resource.content,)
                        properties[checked_in_name] = self._version_href(
                            path, len(versions)
                        )
                    elif action == "checkout":
                        if not versions or checked_out:
                            return self._respond(409, b"Conflict")
                        properties.pop(checked_in_name, None)
                        properties[checked_out_name] = checked_in or (
                            self._version_href(path, len(versions))
                        )
                    elif action == "checkin":
                        if not checked_out:
                            return self._respond(409, b"Conflict")
                        versions = versions + (resource.content,)
                        properties.pop(checked_out_name, None)
                        properties[checked_in_name] = self._version_href(
                            path, len(versions)
                        )
                    elif action == "uncheckout":
                        if not checked_out:
                            return self._respond(409, b"Conflict")
                        resource = replace(resource, content=versions[-1])
                        properties.pop(checked_out_name, None)
                        properties[checked_in_name] = self._version_href(
                            path, len(versions)
                        )
                    owner._resources[path] = replace(
                        resource, properties=properties, versions=versions
                    )
                self._respond(200, b"")
            def _version_href(self, path, number):
                return "%s?version=%d" % (path, number)
            def do_REPORT(self):
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    report = ET.fromstring(body)
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                if report.tag != "{DAV:}version-tree":
                    return self._respond(400, b"Bad Request")
                path = self._normalized_resource_path(self._path())
                with owner._lock:
                    if not owner._authorized(self): return
                    if not owner._supports_versioning:
                        return self._respond(405, b"Method Not Allowed")
                    resource = owner._resources.get(path)
                    if resource is None or not resource.versions:
                        return self._respond(404, b"Not Found")
                    if owner._report_response_body is not None:
                        return self._respond(
                            207, owner._report_response_body,
                            {"Content-Type": "application/xml; charset=utf-8"},
                        )
                    xml = (
                        "<?xml version='1.0'?>"
                        "<D:multistatus xmlns:D='DAV:'>"
                    )
                    for number, content in enumerate(resource.versions, 1):
                        href = quote(
                            self._version_href(path, number), safe="/?="
                        )
                        xml += (
                            "<D:response><D:href>" + href + "</D:href>"
                            "<D:propstat><D:prop><D:version-name>"
                            + str(number)
                            + "</D:version-name><D:creator-displayname>"
                            "contract</D:creator-displayname>"
                            "<D:getcontentlength>" + str(len(content))
                            + "</D:getcontentlength><D:getlastmodified>"
                            + escape(resource.modified)
                            + "</D:getlastmodified><D:successor-set/>"
                            "</D:prop><D:status>HTTP/1.1 200 OK</D:status>"
                            "</D:propstat></D:response>"
                        )
                    xml += "</D:multistatus>"
                self._respond(
                    207, xml.encode(),
                    {"Content-Type": "application/xml; charset=utf-8"},
                )
            def do_LABEL(self):
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    label = ET.fromstring(body)
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                actions = list(label)
                if label.tag != "{DAV:}label" or len(actions) != 1:
                    return self._respond(400, b"Bad Request")
                action = actions[0].tag.rsplit("}", 1)[-1]
                name = actions[0].findtext("{DAV:}label-name")
                if action not in {"add", "set", "remove"} or not name:
                    return self._respond(400, b"Bad Request")
                path = self._normalized_resource_path(self._path())
                with owner._lock:
                    if not owner._authorized(self): return
                    if not owner._supports_versioning:
                        return self._respond(405, b"Method Not Allowed")
                    resource = owner._resources.get(path)
                    if resource is None:
                        return self._respond(404, b"Not Found")
                    if not resource.versions:
                        return self._respond(409, b"Conflict")
                    labels = list(resource.labels)
                    if action == "set":
                        labels = [name]
                    elif action == "add" and name not in labels:
                        labels.append(name)
                    elif action == "remove":
                        if name not in labels:
                            return self._respond(409, b"Conflict")
                        labels.remove(name)
                    owner._resources[path] = replace(
                        resource, labels=tuple(labels)
                    )
                self._respond(200, b"")

            def _matches_search(self, expression, path, resource):
                operator = expression.tag.rsplit("}", 1)[-1]
                children = list(expression)
                if operator == "and":
                    return all(
                        self._matches_search(child, path, resource)
                        for child in children
                    )
                if operator == "or":
                    return any(
                        self._matches_search(child, path, resource)
                        for child in children
                    )
                if operator == "not":
                    return not children or not self._matches_search(
                        children[0], path, resource
                    )
                if operator == "contains":
                    needle = "".join(expression.itertext()).casefold()
                    content = resource.content.decode(
                        "utf-8", errors="replace"
                    ).casefold()
                    return needle in content
                prop = expression.find("{DAV:}prop")
                if prop is None or not list(prop):
                    return False
                property_name = list(prop)[0].tag
                value = self._search_value(property_name, path, resource)
                literal = expression.findtext("{DAV:}literal")
                if value is None or literal is None:
                    return False
                try:
                    left, right = float(value), float(literal)
                except ValueError:
                    left, right = value, literal
                if operator == "like":
                    return fnmatch.fnmatchcase(
                        str(value).casefold(), str(literal).casefold()
                    )
                comparisons = {
                    "eq": lambda: left == right,
                    "gt": lambda: left > right,
                    "gte": lambda: left >= right,
                    "lt": lambda: left < right,
                    "lte": lambda: left <= right,
                }
                compare = comparisons.get(operator)
                return compare() if compare else False
            def _search_value(self, name, path, resource):
                if name == "{DAV:}getcontentlength":
                    return str(len(resource.content))
                if name == "{DAV:}getlastmodified":
                    return resource.modified
                if name == "{DAV:}displayname":
                    return path.rstrip("/").rsplit("/", 1)[-1]
                if name == "{DAV:}resourcetype":
                    return "collection" if resource.is_collection else ""
                return resource.properties.get(name)
            def _search_order(self, request_root):
                orders = []
                for item in request_root.findall(
                    ".//{DAV:}orderby/{DAV:}order"
                ):
                    prop = item.find("{DAV:}prop")
                    if prop is None or not list(prop):
                        continue
                    orders.append((
                        list(prop)[0].tag,
                        item.find("{DAV:}descending") is not None,
                    ))
                return orders
            def _search_sort_value(self, value):
                if value is None:
                    return (2, "")
                try:
                    return (0, float(value))
                except ValueError:
                    return (1, value.casefold())
            def do_PROPPATCH(self):
                path = self._path()
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    request_root = ET.fromstring(body)
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                with owner._lock:
                    if not owner._authorized(self): return
                    target = self._normalized_resource_path(path)
                    resource = owner._resources.get(target)
                    if resource is None:
                        return self._respond(404, b"Not Found")
                    properties = dict(resource.properties)
                    changed = []
                    for operation in request_root:
                        action = operation.tag.rsplit("}", 1)[-1]
                        prop = operation.find("{DAV:}prop")
                        if action not in ("set", "remove") or prop is None:
                            return self._respond(400, b"Bad Request")
                        for item in prop:
                            changed.append(item.tag)
                            if action == "set":
                                properties[item.tag] = "".join(item.itertext())
                            else:
                                properties.pop(item.tag, None)
                    owner._resources[target] = replace(
                        resource, properties=properties
                    )
                prop_xml = "".join(
                    self._property_element(name, None) for name in changed
                )
                response = (
                    "<?xml version='1.0'?><D:multistatus xmlns:D='DAV:'>"
                    "<D:response><D:href>"
                    + quote(target, safe="/") + "</D:href>"
                    "<D:propstat><D:prop>" + prop_xml + "</D:prop>"
                    "<D:status>HTTP/1.1 200 OK</D:status>"
                    "</D:propstat></D:response></D:multistatus>"
                )
                self._respond(
                    207, response.encode(),
                    {"Content-Type": "application/xml; charset=utf-8"},
                )
            def do_LOCK(self):
                path = self._path()
                body_length = int(self.headers.get("Content-Length", "0"))
                body = self.rfile.read(body_length) if body_length else b""
                try:
                    request_root = ET.fromstring(body) if body else None
                except ET.ParseError:
                    return self._respond(400, b"Bad Request")
                with owner._lock:
                    if not owner._authorized(self): return
                    redirect = owner._lock_redirects.get(path)
                    if redirect is not None:
                        return self._respond(
                            301, b"Moved Permanently", {"Location": redirect}
                        )
                    if not owner._supports_locks:
                        return self._respond(405, b"Method Not Allowed")
                    if (
                        request_root is not None
                        and owner._lock_status is not None
                    ):
                        return self._respond(
                            owner._lock_status, b"LOCK failed"
                        )
                    target = self._normalized_resource_path(path)
                    resource = owner._resources.get(target)
                    if resource is None:
                        return self._respond(404, b"Not Found")
                    if request_root is None:
                        token = self.headers.get("If", "").strip("() <> ")
                        locks = self._resource_locks(resource)
                        lock = next(
                            (item for item in locks
                             if item.token == token),
                            None,
                        )
                        if lock is None:
                            return self._respond(412, b"Precondition Failed")
                        lock = replace(
                            lock,
                            timeout=self.headers.get("Timeout", lock.timeout),
                        )
                        locks = [
                            lock if item.token == token else item
                            for item in locks
                        ]
                        resource = self._replace_resource_locks(resource, locks)
                        owner._resources[target] = resource
                    else:
                        scope = (
                            "shared" if request_root.find(
                                ".//{DAV:}shared"
                            ) is not None else "exclusive"
                        )
                        default_depth = (
                            "infinity" if resource.is_collection else "0"
                        )
                        depth = self.headers.get("Depth", default_depth)
                        active_locks = self._active_locks(target)
                        if any(
                            lock.scope == "exclusive" or scope == "exclusive"
                            for _, lock in active_locks
                        ):
                            return self._respond(423, b"Locked")
                        if depth.lower() == "infinity":
                            prefix = target.rstrip("/") + "/"
                            for name, candidate in owner._resources.items():
                                if not name.startswith(prefix):
                                    continue
                                if any(
                                    lock.scope == "exclusive"
                                    or scope == "exclusive"
                                    for lock in self._resource_locks(candidate)
                                ):
                                    return self._respond(423, b"Locked")
                        owner_element = request_root.find(".//{DAV:}owner")
                        lock_owner = (
                            "".join(owner_element.itertext()).strip()
                            if owner_element is not None else None
                        ) or None
                        owner._lock_counter += 1
                        lock = LockState(
                            "opaquelocktoken:%d" % owner._lock_counter,
                            lock_owner,
                            scope,
                            depth,
                            self.headers.get("Timeout", "Infinite"),
                        )
                        resource = self._replace_resource_locks(
                            resource, self._resource_locks(resource) + [lock]
                        )
                        owner._resources[target] = resource
                return self._lock_response(target, lock)
            def do_UNLOCK(self):
                path = self._path()
                with owner._lock:
                    if not owner._authorized(self): return
                    if not owner._supports_locks:
                        return self._respond(405, b"Method Not Allowed")
                    target = self._normalized_resource_path(path)
                    resource = owner._resources.get(target)
                    if resource is None:
                        return self._respond(404, b"Not Found")
                    token = self.headers.get("Lock-Token", "").strip("<>")
                    locks = self._resource_locks(resource)
                    if not any(lock.token == token for lock in locks):
                        return self._respond(409, b"Conflict")
                    remaining = [lock for lock in locks if lock.token != token]
                    owner._resources[target] = self._replace_resource_locks(
                        resource, remaining
                    )
                self._respond(204, b"")
            def _normalized_resource_path(self, path):
                if path in owner._resources:
                    return path
                resource_path = path.rstrip("/")
                if resource_path in owner._resources:
                    return resource_path
                collection_path = resource_path + "/"
                return (
                    collection_path
                    if collection_path in owner._resources else path
                )
            def _resource_locks(self, resource):
                locks = []
                if resource.lock_token:
                    locks.append(LockState(
                        resource.lock_token,
                        resource.lock_owner,
                        resource.lock_scope,
                        resource.lock_depth,
                        resource.lock_timeout,
                    ))
                locks.extend(resource.additional_locks)
                return locks
            def _replace_resource_locks(self, resource, locks):
                if not locks:
                    return replace(
                        resource,
                        lock_token=None,
                        lock_owner=None,
                        lock_scope="exclusive",
                        lock_depth="0",
                        lock_timeout="Infinite",
                        additional_locks=(),
                    )
                primary, *additional = locks
                return replace(
                    resource,
                    lock_token=primary.token,
                    lock_owner=primary.owner,
                    lock_scope=primary.scope,
                    lock_depth=primary.depth,
                    lock_timeout=primary.timeout,
                    additional_locks=tuple(additional),
                )
            def _active_locks(self, path):
                active = []
                for lock_root, resource in owner._resources.items():
                    for lock in self._resource_locks(resource):
                        if path == lock_root or (
                            lock.depth.lower() == "infinity"
                            and path.startswith(lock_root.rstrip("/") + "/")
                        ):
                            active.append((lock_root, lock))
                return active
            def _lock_response(self, path, lock):
                xml = (
                    "<?xml version='1.0'?><D:prop xmlns:D='DAV:'>"
                    + self._lockdiscovery_element([(path, lock)])
                    + "</D:prop>"
                )
                return self._respond(
                    200, xml.encode(), {
                        "Lock-Token": "<" + lock.token + ">",
                        "Content-Type": "application/xml; charset=utf-8",
                    },
                )
            def _lockdiscovery_element(self, locks):
                if not locks:
                    return "<D:lockdiscovery/>"
                active = "".join(
                    self._activelock_element(path, lock)
                    for path, lock in locks
                )
                return "<D:lockdiscovery>" + active + "</D:lockdiscovery>"
            def _activelock_element(self, path, lock):
                owner_xml = (
                    "<D:owner>" + escape(lock.owner) + "</D:owner>"
                    if lock.owner else ""
                )
                lock_root = (
                    "http://" + self.headers.get("Host", "127.0.0.1:18080")
                    + quote(path, safe="/")
                )
                timeout_xml = (
                    "" if owner._omit_lock_timeout else
                    "<D:timeout>" + escape(lock.timeout) + "</D:timeout>"
                )
                return (
                    "<D:activelock><D:locktype><D:write/></D:locktype>"
                    "<D:lockscope><D:" + lock.scope + "/></D:lockscope>"
                    "<D:depth>" + escape(lock.depth) + "</D:depth>"
                    + owner_xml + timeout_xml
                    + "<D:locktoken><D:href>"
                    + escape(lock.token)
                    + "</D:href></D:locktoken><D:lockroot><D:href>"
                    + escape(lock_root)
                    + "</D:href></D:lockroot></D:activelock>"
                )
            def _property_element(self, name, value):
                if name.startswith("{") and "}" in name:
                    namespace, local_name = name[1:].split("}", 1)
                    prefix = "D" if namespace == "DAV:" else "P"
                    namespace_attr = (
                        "" if prefix == "D"
                        else " xmlns:P=" + quoteattr(namespace)
                    )
                    tag = prefix + ":" + local_name
                else:
                    namespace_attr = ""
                    tag = name
                if value is None:
                    return "<" + tag + namespace_attr + "/>"
                return (
                    "<" + tag + namespace_attr + ">" + escape(value)
                    + "</" + tag + ">"
                )
            def do_MOVE(self): self._transfer(move=True)
            def do_COPY(self): self._transfer(move=False)
            def _transfer(self, move):
                src = self._path()
                dest = urlsplit(self.headers.get("Destination", "")).path
                with owner._lock:
                    if not owner._authorized(self): return
                    source = src if src in owner._resources else src.rstrip("/") + "/"
                    if source not in owner._resources: return self._respond(404, b"Not Found")
                    if not dest: return self._respond(400, b"Bad Request")
                    if owner._resources[source].is_collection:
                        source_prefix = source.rstrip("/") + "/"
                        destination = dest.rstrip("/") + "/"
                        selected = [p for p in owner._resources if p == source or p.startswith(source_prefix)]
                        for old_path in selected:
                            new_path = destination + old_path[len(source_prefix):] if old_path != source else destination
                            owner._resources[new_path] = replace(owner._resources[old_path], path=new_path)
                        if move:
                            for old_path in selected:
                                del owner._resources[old_path]
                    else:
                        destination = dest
                        owner._resources[destination] = replace(owner._resources[source], path=destination)
                        if move: del owner._resources[source]
                self._respond(201, b"")
            def _serve_read(self, head=False):
                path = self._path()
                with owner._lock:
                    if not owner._authorized(self): return
                    resource = owner._resources.get(path)
                    if not resource or resource.is_collection: return self._respond(404, b"Not Found")
                    content = resource.content
                status = 200
                headers = {
                    "Content-Length": str(len(content)),
                    "Last-Modified": owner.FIXED_TIME,
                    "Accept-Ranges": "bytes",
                }
                etag = owner._etags.get(path)
                if etag:
                    headers["ETag"] = etag
                range_header = self.headers.get("Range")
                if (range_header and range_header.startswith("bytes=")
                        and "," not in range_header):
                    first, separator, last = range_header[6:].partition("-")
                    if (separator and first.isdigit()
                            and (not last or last.isdigit())):
                        start = int(first)
                        end = (min(int(last), len(content) - 1)
                               if last else len(content) - 1)
                        if start < len(content) and end >= start:
                            content = content[start:end + 1]
                            status = 206
                            headers["Content-Range"] = (
                                "bytes %d-%d/%d" % (
                                    start, end, len(resource.content)
                                )
                            )
                            headers["Content-Length"] = str(len(content))
                self._respond(status, b"" if head else content, headers)
            def _path(self):
                return unquote(urlsplit(self.path).path)
            def _respond(self, status, body, headers=None):
                self.send_response(status)
                for key, value in (headers or {}).items(): self.send_header(key, value)
                if not any(key.lower() == "content-length" for key in (headers or {})):
                    self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                if body: self.wfile.write(body)
            def _auth_check(self):
                return owner._authorized(self)

        setattr(Handler, "do_VERSION-CONTROL", Handler.do_VERSION_CONTROL)
        self._handler = Handler
        self._httpd = None
        self._thread = None
        self._scheme = "http"

    def _reset_state(self):
        self._authenticated_request_count = 0
        self._authentication_challenge_count = 0
        self._lock_counter = 0
        self._supports_locks = True
        self._lock_status = None
        self._lock_redirects = {}
        self._omit_lock_timeout = False
        self._supports_dav = True
        self._options_status = None
        self._options_path_statuses = {}
        self._put_status = None
        self._drop_next_get = False
        self._etags = {}
        self._etag_conflict_after_get = None
        self._supports_executable = True
        self._supports_versioning = True
        self._search_response_body = None
        self._report_response_body = None
        self._propfind_status = None
        self._propfind_redirects = {}
        self._propfind_path_statuses = {}
        self._propfind_path_failures = {}
        self._propfind_href_overrides = {}
        self._propfind_resource_statuses = {}
        self._propfind_property_errors = {}
        self._omit_missing_prop_status = False
        self._allprop_property_errors = {}
        self._resources = {
            "/": ResourceState("/", True, b"", self.FIXED_TIME, {}, None, (), ()),
            "/collection/": ResourceState("/collection/", True, b"", self.FIXED_TIME, {}, None, (), ()),
            "/collection/readme.txt": ResourceState("/collection/readme.txt", False, b"Hello, WebDAV!\n", self.FIXED_TIME, {}, None, (), ()),
        }

    def _authorized(self, handler):
        if self._auth is None:
            return True
        supplied = handler.headers.get("Authorization", "")
        expected = "Basic " + base64.b64encode(":".join(self._auth).encode()).decode()
        if supplied == expected:
            self._authenticated_request_count += 1
            return True
        self._authentication_challenge_count += 1
        handler.send_response(401)
        handler.send_header("WWW-Authenticate", 'Basic realm="WebDAV"')
        handler.send_header("Content-Length", "0")
        handler.end_headers()
        return False

    def require_auth(self, username, password):
        self._auth = (username, password)

    def __enter__(self):
        self.start()
        return self

    def __exit__(self, exc_type, exc_value, traceback):
        self.close()
        return False

    def start(self, tls_certfile=None, tls_keyfile=None):
        if self._httpd is not None:
            return
        if tls_keyfile is not None and tls_certfile is None:
            raise ValueError("TLS server certificate file is required")
        httpd = ThreadingHTTPServer(("127.0.0.1", 0), self._handler)
        try:
            if tls_certfile is not None:
                if tls_keyfile is None:
                    raise ValueError("TLS server key file is required")
                context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
                context.load_cert_chain(
                    str(tls_certfile), str(tls_keyfile)
                )
                httpd.socket = context.wrap_socket(
                    httpd.socket, server_side=True
                )
        except BaseException:
            httpd.server_close()
            raise
        self._httpd = httpd
        self._scheme = "https" if tls_certfile is not None else "http"
        self._thread = threading.Thread(
            target=httpd.serve_forever, kwargs={"poll_interval": 0.01},
            daemon=True,
        )
        self._thread.start()

    @property
    def port(self):
        if self._httpd is None:
            raise RuntimeError("WebDAV fixture is not running")
        return self._httpd.server_address[1]

    @property
    def url(self):
        return f"{self._scheme}://127.0.0.1:{self.port}/"

    def reset(self):
        with self._lock:
            self._reset_state()
            self._auth = None

    @property
    def authenticated_request_count(self):
        with self._lock:
            return self._authenticated_request_count

    @property
    def authentication_challenge_count(self):
        with self._lock:
            return self._authentication_challenge_count

    def snapshot(self):
        with self._lock:
            return copy.deepcopy(self._resources)

    def close(self):
        if self._httpd is not None:
            self._httpd.shutdown()
            self._httpd.server_close()
            self._thread.join(timeout=3)
            self._httpd = self._thread = None
