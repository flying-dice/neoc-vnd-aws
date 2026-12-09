Feature: Know why a call failed
  As a developer
  I want a failure to say what failed, as a typed error I can branch on
  So that I can retry what is transient and fix what is a mistake

  Scenario Outline: A request that cannot be signed is refused before anything is sent
    Given a loopback service answering 200 with {}
    And the config has <field> = <value>
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error invalid_input
    And the service received 0 requests

    Examples:
      | field        | value                       |
      | endpoint     | "ftp://localhost"           |
      | endpoint     | "http://localhost/path"     |
      | endpoint     | ""                          |
      | region       | ""                          |
      | region       | "us/east"                   |
      | access_key   | "two words"                 |
      | timeout      | 0                           |
      | timeout      | -3                          |
      | timeout      | 0 / 0                       |
      | content_type | ""                          |
      | session_token | "a\\r\\nx-injected: yes"   |

  Scenario Outline: A timestamp that is not a SigV4 date is refused
    When I call aws.sign_json({ endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }, "dynamodb", "T", "{}", "<timestamp>")
    Then the call raises "invalid_input"

    Examples:
      | timestamp            |
      | 2026-12-04T01:02:03Z |
      | 20261204             |
      | 20261204T010203      |
      | 20261204t010203Z     |

  Scenario: An empty timestamp is refused
    When I call aws.sign_json({ endpoint = "http://localstack:4566", region = "us-east-1", access_key = "test", secret_key = "test" }, "dynamodb", "T", "{}", "")
    Then the call raises "invalid_input"

  Scenario: Nothing listening is a connect error
    Given nothing is listening on the loopback port
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error connect

  Scenario: A service that does not answer is a timeout
    Given a loopback service that does not answer
    And the config has timeout = 0.4
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error timed_out

  Scenario: A connection closed without an answer is a lost connection
    Given a loopback service that closes the connection without answering
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error connection_lost

  Scenario: An answer that is not HTTP is a bad response
    Given a loopback service that answers with something that is not HTTP
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error bad_response

  Scenario Outline: A 2xx answer that is not JSON is an invalid response
    Given a loopback service answering 200 with <text>
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error invalid_response

    Examples:
      | text             |
      | not json         |
      | {"a":1} trailing |
      | [1,              |

  Scenario Outline: A mistaken call is a wrong argument
    When I call <call>
    Then the call raises "<reason>"

    Examples:
      | call                                                                                                                  | reason     |
      | aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = "s", acces_key = "typo" }, "d", "t", "{}", "20261204T010203Z") | acces_key  |
      | aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a" }, "d", "t", "{}", "20261204T010203Z")         | secret_key |
      | aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = 7 }, "d", "t", "{}", "20261204T010203Z") | secret_key |
      | aws.sign_json("http://h", "d", "t", "{}", "20261204T010203Z")                                                         | argument #1 |
      | aws.dynamodb_get_item({ endpoint = "http://h", region = "r", access_key = "a", secret_key = "s" })                   | argument #2 |
      | aws.request_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = "s" }, "d", "t", 42)          | argument #4 |
