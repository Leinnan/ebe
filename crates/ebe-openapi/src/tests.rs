use crate::diff::{ChangeKind, diff_docs};
use crate::emit::{emit_json, emit_yaml};
use crate::ir::*;
use crate::nfa;
use crate::parse::parse_openapi;

#[test]
fn nfa_anchored_and_unanchored_patterns() {
    let slug = nfa::compile("^[a-z0-9-]+$").unwrap();
    assert!(nfa::matches(&slug, "pet-store-1"));
    assert!(!nfa::matches(&slug, "Pet_Store"));
    assert!(!nfa::matches(&slug, ""));

    let digits = nfa::compile("[0-9]{4}").unwrap();
    assert!(nfa::matches(&digits, "card 4242 ok"));
    assert!(!nfa::matches(&digits, "card 42 ok"));

    let alt = nfa::compile("^(cat|dog)(_[0-9]+)?$").unwrap();
    assert!(nfa::matches(&alt, "cat"));
    assert!(nfa::matches(&alt, "dog_42"));
    assert!(!nfa::matches(&alt, "bird"));

    assert!(nfa::compile("[unclosed").is_err());
    assert!(nfa::compile("(a)\\1").is_err());
}

#[test]
fn parse_yaml_and_roundtrip_openapi_31() {
    let yaml = r##"
openapi: "3.1.0"
info:
  title: Pet Store
  version: "1.0.0"
servers:
  - url: https://api.example.com/v1
paths:
  /pets/{id}:
    get:
      operationId: getPet
      summary: Fetch one pet
      parameters:
        - name: id
          in: path
          required: true
          schema:
            type: string
            pattern: "^[a-z0-9-]+$"
      responses:
        "200":
          description: OK
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/Pet"
        "404":
          description: Not Found
          content:
            application/json:
              schema:
                $ref: "#/components/schemas/ApiError"
components:
  schemas:
    Pet:
      type: object
      additionalProperties: false
      required: [id, name]
      properties:
        id:
          type: string
        name:
          type: string
          minLength: 1
          maxLength: 80
        parent:
          $ref: "#/components/schemas/Pet"
    ApiError:
      type: object
      required: [message]
      properties:
        message:
          type: string
"##;

    let parsed = parse_openapi(yaml).unwrap();
    let doc = parsed.doc;
    assert_eq!(doc.info.title, "Pet Store");
    assert_eq!(doc.operations.len(), 1);
    assert_eq!(doc.operations[0].id, "get_pet");
    assert_eq!(doc.schemas.len(), 2);

    // Check recursive self-reference was boxed.
    let pet = &doc.schemas["Pet"];
    if let SchemaKindIr::Object { fields, .. } = &pet.kind {
        let parent = fields.iter().find(|f| f.name == "parent").unwrap();
        assert!(
            matches!(parent.ty.kind, SchemaKindIr::Ref { ref name, boxed: true } if name == "Pet")
        );
    } else {
        panic!("expected Pet object");
    }

    // Round-trip: IR -> JSON -> IR and IR -> YAML -> IR
    let json = emit_json(&doc);
    let reparsed_json = parse_openapi(&json).unwrap().doc;
    assert_eq!(reparsed_json.operations.len(), 1);
    assert_eq!(reparsed_json.schemas.len(), 2);

    let yaml_out = emit_yaml(&doc);
    let reparsed_yaml = parse_openapi(&yaml_out).unwrap().doc;
    assert_eq!(reparsed_yaml.operations.len(), 1);
    assert_eq!(reparsed_yaml.schemas.len(), 2);
}

#[test]
fn diff_detects_breaking_vs_compatible_changes() {
    let v1 = r#"{
      "openapi": "3.1.0",
      "info": {"title": "API", "version": "1.0.0"},
      "paths": {
        "/users": {
          "post": {
            "operationId": "createUser",
            "requestBody": {
              "required": true,
              "content": {
                "application/json": {
                  "schema": {
                    "type": "object",
                    "required": ["email"],
                    "properties": {
                      "email": {"type": "string", "maxLength": 200},
                      "bio": {"type": "string"}
                    }
                  }
                }
              }
            },
            "responses": {
              "201": {
                "description": "Created",
                "content": {
                  "application/json": {
                    "schema": {
                      "type": "object",
                      "required": ["id"],
                      "properties": {
                        "id": {"type": "string"}
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    }"#;

    let v2_breaking = r#"{
      "openapi": "3.1.0",
      "info": {"title": "API", "version": "2.0.0"},
      "paths": {
        "/users": {
          "post": {
            "operationId": "createUser",
            "requestBody": {
              "required": true,
              "content": {
                "application/json": {
                  "schema": {
                    "type": "object",
                    "required": ["email", "bio"],
                    "properties": {
                      "email": {"type": "string", "maxLength": 100},
                      "bio": {"type": "string"}
                    }
                  }
                }
              }
            },
            "responses": {
              "201": {
                "description": "Created",
                "content": {
                  "application/json": {
                    "schema": {
                      "type": "object",
                      "required": ["id"],
                      "properties": {
                        "id": {"type": "string"},
                        "created_at": {"type": "string"}
                      }
                    }
                  }
                }
              }
            }
          }
        }
      }
    }"#;

    let d1 = parse_openapi(v1).unwrap().doc;
    let d2 = parse_openapi(v2_breaking).unwrap().doc;
    let report = diff_docs(&d1, &d2);
    assert!(report.has_breaking());
    let breaking_msgs: Vec<&str> = report
        .changes
        .iter()
        .filter(|c| c.kind == ChangeKind::Breaking)
        .map(|c| c.message.as_str())
        .collect();
    assert!(breaking_msgs.iter().any(|m| m.contains("required")));
    assert!(breaking_msgs.iter().any(|m| m.contains("max_len")));
}
