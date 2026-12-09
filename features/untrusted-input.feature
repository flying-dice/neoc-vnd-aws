Feature: Untrusted input
  As an application that calls AWS with values it did not write
  I want hostile input to be refused or carried through unchanged
  So that a header cannot be injected, a secret cannot leak and a reply cannot crash the script

  Scenario: A CR LF in the target cannot inject a header
    Given a loopback service answering 200 with {}
    When I request a target with a line break in it
    Then the call raises the typed error invalid_input
    And the service received 0 requests

  Scenario Outline: An endpoint that is not a plain host and port is refused
    Given a loopback service answering 200 with {}
    And the config has endpoint = "<endpoint>"
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error invalid_input
    And the service received 0 requests

    Examples:
      | endpoint                       |
      | http://user:pass@127.0.0.1:1   |
      | http://127.0.0.1:1/../x        |
      | http://127.0.0.1:1?x=1         |
      | http://127.0.0.1:1#frag        |
      | http://[::1]:1                 |
      | file:///etc/passwd             |

  Scenario: A reply nested far deeper than JSON allows is refused, not overflowed
    Given a loopback service whose 200 answer is a JSON document nested 200 levels deep
    When I get a DynamoDB item with the body {}
    Then the call raises the typed error invalid_response

  Scenario: An error text that is not UTF-8 comes back byte for byte
    Given a loopback service whose 500 answer is text that is not UTF-8
    When I get a DynamoDB item with the body {}
    Then I get no reply, the status 500 and the bytes that were sent

  Scenario: The secret key is in no result and no error
    Given the config signs with the secret SECRET-KEY-FIXTURE-0123
    And a loopback service answering 500 with {"__type":"InternalServerError"}
    When I get a DynamoDB item with the body {}
    Then no error or result mentions the secret SECRET-KEY-FIXTURE-0123

  Scenario: The secret key is not in the signed headers
    When I call (function() local h = aws.sign_json({ endpoint = "http://h", region = "r", access_key = "a", secret_key = "SECRET-KEY-FIXTURE-0123", session_token = "tok" }, "d", "t", "{}", "20261204T010203Z"); for _, value in h do if string.find(value, "SECRET-KEY-FIXTURE-0123", 1, true) then return false end end return true end)()
    Then I get the value true
